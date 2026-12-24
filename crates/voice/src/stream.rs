// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit a0e72cc,
// file `crates/discord-voice/src/transport.rs` (`run_stream_inner`, `StreamAudio`,
// `announce_video`, `stream_video_packet`, `decrypt_video`, `receive_stream_video`,
// `VideoWatch`, `invalidate_stream`) and its test module `test_stream.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//
// RustCord changes: H.264 only (no H.265/AV1 negotiation); diagnostics removed; heartbeat
// round trips reported; capture failures end the stream with their reason; RustCord's TLS
// connector and DAVE group helper; larger UDP socket buffers; statistics for the app.
// Signaling order, pacing, RTX/NACK, PLI, receiver and transport-wide feedback, sink wants
// and A/V sync follow Serein.
//! One Go Live connection (sending your screen or watching someone's) on its own voice
//! gateway, sharing the call's DAVE identity. Discord's stream signaling is unofficial.
use crate::{
    PlaybackFrame,
    crypto::{Dave, Encryption, H264_PAYLOAD_TYPE, Identity, MAX_PACKET, MODE, RTX_PAYLOAD_TYPE},
    transport::{
        PEER_GRACE, UdpFailures, acknowledges, discovery, discovery_request, id, json_send,
        negotiation_timeout, number, open_socket, public_ip, send, tls_connector,
        transient_receive, transition, udp_keepalive,
    },
    video_receive::{
        DecoderQueue, Encoded, Receivers, VideoSink, pli, remove as remove_decoder, retain_sources,
        spawn_decoder,
    },
};
use futures_util::StreamExt;
use opus2::{Application, Bitrate, Channels, Encoder};
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    time::{Instant, MissedTickBehavior, timeout},
};
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

/// Go Live credentials: STREAM_CREATE's RTC server, STREAM_SERVER_UPDATE's token and your
/// call session. The session ID and token are zeroized when dropped.
pub(crate) struct StreamCredentials {
    pub user: u64,
    /// Identify `server_id`: STREAM_CREATE `rtc_server_id`.
    pub server: u64,
    pub session: Zeroizing<String>,
    pub token: Zeroizing<String>,
}

/// Progress of one stream connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamStatus {
    Connecting,
    Discovering,
    Securing,
    /// Joined and secured, but nobody else is in the stream yet.
    WaitingForPeer,
    /// Media flows: RustCord's first keyframe went out, or it subscribed as a viewer.
    Ready,
    Ping(u32),
}

/// Unofficial: the stream's MLS group is `rtc_server_id - 1` (Serein's mapping, from
/// discord-native-voice's stream client).
pub(crate) fn dave_group(rtc_server: u64) -> Result<u64, &'static str> {
    rtc_server
        .checked_sub(1)
        .filter(|id| *id != 0)
        .ok_or("Unsupported Discord stream media-session identifier")
}

/// Video stops that no loss explains still need a keyframe request, so recovery cannot depend
/// on the depacketizer noticing a gap. Ask again after this long without a decoded picture.
const VIDEO_STALL: Duration = Duration::from_secs(1);
/// Discord stops forwarding video when a viewer's sink wants lapse, so refresh them while
/// watching, and sooner while video is stalled.
const SINK_WANTS_INTERVAL: Duration = Duration::from_secs(5);
const SINK_WANTS_STALLED_INTERVAL: Duration = Duration::from_secs(1);
/// UDP receive buffer. A 1440p/4K keyframe arrives as hundreds of packets in a few
/// milliseconds; Windows' 64 KiB default overflows whenever this media thread is briefly
/// busy, and every kernel drop becomes a NACK, a keyframe request and, through
/// transport-wide feedback, apparent congestion that makes the sender lower its quality.
const RECEIVE_BUFFER: usize = 4 * 1024 * 1024;
/// UDP send buffer: paced 20 Mbit/s keyframe bursts must not fail `try_send`.
const SEND_BUFFER: usize = 1024 * 1024;

/// Best effort: the OS may cap the sizes (Linux `rmem_max`), which only keeps its default.
fn enlarge_buffers(socket: &UdpSocket) {
    let socket = socket2::SockRef::from(socket);
    let _ = socket.set_recv_buffer_size(RECEIVE_BUFFER);
    let _ = socket.set_send_buffer_size(SEND_BUFFER);
}

struct StreamReady(Arc<AtomicBool>);
impl StreamReady {
    fn new(ready: Arc<AtomicBool>) -> Self {
        ready.store(false, Ordering::Release);
        Self(ready)
    }
}
impl Drop for StreamReady {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(crate) const STREAM_AUDIO_FRAME: usize = 1920;
// 100 ms stereo PCM, reserved once (38,400 bytes); trim before extending.
const STREAM_AUDIO_PENDING: usize = STREAM_AUDIO_FRAME * 5;

struct StreamAudio {
    encoder: Encoder,
    pending: Vec<f32>,
    speaking: bool,
    last_tick: Instant,
}
impl StreamAudio {
    fn clear(&mut self) {
        self.pending.clear();
        self.speaking = false;
    }
    fn next(
        &mut self,
        source: &mut tokio::sync::mpsc::Receiver<crate::screen::AudioChunk>,
        epoch: u64,
        secure: bool,
        now: Instant,
    ) -> Option<[f32; STREAM_AUDIO_FRAME]> {
        let enabled = secure && now.duration_since(self.last_tick) < Duration::from_millis(100);
        self.last_tick = now;
        if !enabled {
            self.clear();
        }
        // Snapshot the queue length: a busy capture producer cannot starve signaling.
        for _ in 0..source.len().min(source.max_capacity()) {
            let Ok(chunk) = source.try_recv() else { break };
            if chunk.epoch != epoch {
                continue;
            }
            let chunk = chunk.samples;
            if !enabled
                || chunk.is_empty()
                || chunk.len() > crate::screen::MAX_AUDIO_SAMPLES
                || !chunk.len().is_multiple_of(2)
                || !chunk.iter().all(|sample| sample.is_finite())
            {
                continue;
            }
            let chunk = &chunk[chunk.len().saturating_sub(STREAM_AUDIO_PENDING)..];
            let excess = (self.pending.len() + chunk.len()).saturating_sub(STREAM_AUDIO_PENDING);
            self.pending.drain(..excess);
            self.pending
                .extend(chunk.iter().map(|sample| sample.clamp(-1.0, 1.0)));
        }
        if self.pending.len() < STREAM_AUDIO_FRAME {
            return None;
        }
        let frame = std::array::from_fn(|i| self.pending[i]);
        self.pending.drain(..STREAM_AUDIO_FRAME);
        Some(frame)
    }
}

fn soundshare_announcement(audio: &mut Option<StreamAudio>, ssrc: u32) -> Option<Value> {
    let audio = audio.as_mut()?;
    audio.speaking = true;
    Some(json!({"op":5,"d":{"speaking":2,"delay":0,"ssrc":ssrc}}))
}

/// Unofficial Go Live codec signaling; payload assignments are chosen by this client.
fn stream_codecs(sending: bool, receiving: bool) -> Vec<Value> {
    vec![
        json!({"name":"opus","type":"audio","priority":1000,"payload_type":120}),
        json!({"name":"H264","type":"video","priority":1000,"payload_type":101,"rtx_payload_type":102,"encode":sending,"decode":receiving}),
    ]
}
fn h264_selected(data: &Value) -> bool {
    data["video_codec"]
        .as_str()
        .is_some_and(|codec| codec.eq_ignore_ascii_case("H264"))
}

/// Route authenticated video by RustCord's advertised receive payload assignments; RTX restores
/// the original SSRC and sequence (RFC 4588).
pub(crate) fn stream_video_packet(
    receivers: &mut Receivers,
    mut rtp: crate::crypto::Rtp,
) -> Option<crate::crypto::Rtp> {
    match rtp.payload_type {
        H264_PAYLOAD_TYPE => {}
        RTX_PAYLOAD_TYPE => {
            let (media, sequence) = receivers.restore_rtx(rtp.ssrc, &mut rtp.payload)?;
            rtp.ssrc = media;
            rtp.sequence = sequence;
            rtp.payload_type = H264_PAYLOAD_TYPE;
        }
        _ => return None,
    }
    Some(rtp)
}

/// Request each announced media SSRC explicitly. Keep the wildcard for sources
/// that have not been announced yet. RTX follows its primary subscription.
fn stream_sink_wants(receivers: &Receivers) -> Value {
    let mut wants = json!({"any":100});
    for source in receivers.media_sources() {
        wants[source.to_string()] = json!(100);
    }
    json!({"op":15,"d":wants})
}

/// Bind every video SSRC of a client announcement (opcode 12) to its user; zero clears them.
fn announce_video(
    receivers: &mut Receivers,
    decoder: &DecoderQueue,
    user: u64,
    data: &Value,
) -> Result<(), &'static str> {
    let ssrc = |value: &Value| value.as_u64().and_then(|v| u32::try_from(v).ok());
    let streams = data
        .get("streams")
        .map(|value| value.as_array().ok_or("Invalid video stream announcement"))
        .transpose()?;
    let primary = data
        .get("video_ssrc")
        .map(|value| ssrc(value).ok_or("Invalid video SSRC"))
        .transpose()?;
    let mut sources = Vec::with_capacity(5);
    if let Some(primary) = primary.filter(|value| *value != 0) {
        sources.push((primary, ssrc(&data["rtx_ssrc"])));
    }
    for stream in streams.into_iter().flatten().take(4) {
        if (stream.get("type").is_none() || stream["type"] == "video")
            && let Some(value) = ssrc(&stream["ssrc"]).filter(|v| *v != 0)
        {
            sources.push((value, ssrc(&stream["rtx_ssrc"])));
        }
    }
    if streams.is_some() {
        // A present list is the current snapshot; absent lists are partial updates.
        let keep: Vec<_> = sources.iter().map(|(ssrc, _)| *ssrc).collect();
        receivers.retain_user_sources(user, &keep);
    } else if primary == Some(0) {
        receivers.remove(user);
    }
    for (ssrc, rtx) in sources {
        receivers.announce(user, ssrc)?;
        if let Some(rtx) = rtx {
            receivers.announce_rtx(ssrc, rtx)?;
        }
    }
    retain_sources(decoder, receivers);
    Ok(())
}

/// Authenticate a complete picture and enforce keyframe recovery before queuing it.
/// An existing camera decoder may try predictions while the receiver still requests an IDR.
pub(crate) fn decrypt_video(
    receivers: &mut Receivers,
    dave: &mut Dave,
    received: &crate::video_receive::Received,
    allow_prediction_during_recovery: bool,
) -> Option<Encoded> {
    let user = received.user;
    if !dave.contains(user) {
        return None;
    }
    let Ok(data) = dave.session.decrypt(user, davey::MediaType::VIDEO, &received.data) else {
        receivers.require_keyframe(user);
        return None;
    };
    let keyframe = crate::video_codec::is_keyframe(&data);
    if !receivers.accept(user, keyframe) && !allow_prediction_during_recovery {
        return None;
    }
    Some(Encoded {
        user,
        data,
        keyframe,
        rotation: received.rotation,
    })
}

/// Moves complete pictures into playout; returns how many were dropped on the way (no
/// DAVE key, waiting for a keyframe, unschedulable).
fn receive_stream_video(
    receivers: &mut Receivers,
    playout: &mut crate::video_playout::Playout,
    sync: &mut crate::stream_sync::Sync,
    dave: &mut Dave,
    mut first: Option<crate::video_receive::Received>,
) -> u64 {
    let mut dropped = 0;
    while let Some(received) = first.take().or_else(|| receivers.pop_timed()) {
        let Some(frame) = decrypt_video(receivers, dave, &received, false) else {
            dropped += 1;
            continue;
        };
        let timed = crate::video_playout::Timed {
            frame,
            source: received.source,
        };
        let now = std::time::Instant::now();
        let deadline = sync.deadline(
            received.user,
            received.source,
            90_000,
            received.timestamp,
            now,
        );
        let Some(presentation) = sync.presentation(received.user, deadline) else {
            dropped += 1;
            receivers.require_keyframe(received.user);
            continue;
        };
        if let Err(user) = playout.push_presented(timed, now, presentation) {
            dropped += 1;
            receivers.require_keyframe(user);
        }
    }
    dropped
}

/// Notices video that stopped without observable loss.
struct VideoWatch {
    last_picture_at: Instant,
    pictures: u64,
}
impl VideoWatch {
    fn new() -> Self {
        Self {
            last_picture_at: Instant::now(),
            pictures: 0,
        }
    }
    /// Returns true while video is stalled: a source is announced but no picture arrived
    /// recently. Every announced sender is asked for a keyframe for as long as that holds.
    fn tick(
        &mut self,
        receivers: &mut Receivers,
        decoder: Option<&DecoderQueue>,
        now: Instant,
    ) -> bool {
        let Some(decoder) = decoder else { return false };
        let pictures = decoder.counters.pictures.load(Ordering::Relaxed);
        if pictures != self.pictures {
            self.pictures = pictures;
            self.last_picture_at = now;
        }
        // A clean stop leaves nothing marked lost, so only elapsed time can reveal it.
        let stalled = receivers.has_sources()
            && now.saturating_duration_since(self.last_picture_at) >= VIDEO_STALL;
        if stalled {
            receivers.require_all_keyframes();
        }
        stalled
    }
}

fn invalidate_stream(video: &mut Option<crate::screen::Video>, audio: &mut Option<StreamAudio>) {
    if let Some(audio) = audio {
        audio.clear();
    }
    if let Some(video) = video {
        video.ready.store(false, Ordering::Release);
        video.audio_epoch.fetch_add(1, Ordering::AcqRel);
        video.keyframe.store(true, Ordering::Release);
        for _ in 0..video.frames.len() {
            let _ = video.frames.try_recv();
        }
        if let Some(source) = &mut video.audio {
            for _ in 0..source.len() {
                let _ = source.try_recv();
            }
        }
    }
}

/// The encoder for a share's system audio, when it shares any.
fn share_encoder(audio: bool) -> Result<Option<StreamAudio>, &'static str> {
    if !audio {
        return Ok(None);
    }
    let mut encoder = Encoder::new(48_000, Channels::Stereo, Application::Audio)
        .map_err(|_| "Stream audio encoder initialization failed")?;
    encoder
        .set_bitrate(Bitrate::Bits(128_000))
        .map_err(|_| "Stream audio bitrate configuration failed")?;
    Ok(Some(StreamAudio {
        encoder,
        pending: Vec::with_capacity(STREAM_AUDIO_PENDING),
        speaking: false,
        last_tick: Instant::now(),
    }))
}

/// The video op 12 announces for a share: its SSRCs and what it sends at most. Discord's
/// clients send it again, with the same SSRCs, whenever the stream's quality changes.
fn video_announcement(audio_ssrc: u32, video_ssrc: u32, rtx_ssrc: u32, settings: &crate::screen::Settings) -> Value {
    let streams = json!([{"type":"video","rid":"100","ssrc":video_ssrc,"active":true,"quality":100,"rtx_ssrc":rtx_ssrc,"max_bitrate":settings.bit_rate(),"max_framerate":settings.fps,"max_resolution":{"type":"fixed","width":settings.width,"height":settings.height}}]);
    json!({"op":12,"d":{"audio_ssrc":audio_ssrc,"video_ssrc":video_ssrc,"rtx_ssrc":rtx_ssrc,"streams":streams}})
}

/// Send your screen (`video`) or watch a stream (`sink`, `audio`) until stopped or failed.
/// Settings arriving on `changes` are what the share's capture switched to (another source,
/// quality or system audio); the same connection announces them.
///
/// `credentials.server` is the stream RTC server ID. Discord has not documented the
/// stream MLS group mapping; the `rtc_server_id - 1` mapping is implementation evidence only.
#[allow(clippy::too_many_arguments)] // Media inputs plus the loopback-only test endpoint.
pub(crate) async fn run_stream(
    credentials: StreamCredentials,
    identity: Arc<Identity>,
    mut video: Option<crate::screen::Video>,
    sink: Option<VideoSink>,
    audio: Option<SyncSender<PlaybackFrame>>,
    emit: impl Fn(StreamStatus),
    url: String,
    allow_loopback: bool,
    mut changes: Option<tokio::sync::mpsc::Receiver<crate::screen::Settings>>,
) -> Result<(), &'static str> {
    // Acquire 1 ms OS timer resolution while streaming/watching so playout deadlines
    // and frame pacing wake on time for smooth 60 FPS video.
    let _timer_resolution = crate::timer::Resolution::acquire();
    // Statistics: what RustCord receives (watching) or sends (streaming).
    let stats = sink
        .as_ref()
        .map(|sink| sink.stats.clone())
        .or_else(|| video.as_ref().map(|video| video.stats.clone()))
        .unwrap_or_default();
    let (decoder, lost) = match sink.map(spawn_decoder).transpose()? {
        Some((decoder, lost)) => (Some(decoder), Some(lost)),
        None => (None, None),
    };
    let mut receivers = Receivers::default();
    let mut next_keyframe = Instant::now();
    let mut mixer = crate::stream_audio_receive::Audio::default();
    let mut sync = crate::stream_sync::Sync::default();
    let mut next_sink_wants = Instant::now();
    let mut next_receive_stats = Instant::now() + Duration::from_secs(10);
    let mut next_feedback_log = Instant::now() + Duration::from_secs(5);
    let mut rejected_video = 0u64;
    let mut routed_video = 0u64;
    let mut next_receive_report = Instant::now();
    let mut next_transport_feedback = Instant::now();
    let mut transport_feedback =
        crate::transport_feedback::TransportFeedback::new(Instant::now().into_std());
    let mut receive_reports = crate::video_feedback::ReceiveReports::new(Instant::now().into_std());
    let mut watch = VideoWatch::new();
    let mut receive_tick = Instant::now();
    // Shared system audio: 20 ms stereo Opus frames on the stream's own audio SSRC.
    let mut share_audio = share_encoder(video.as_ref().is_some_and(|video| video.settings.audio))?;
    // Audio has its own RTP sequence space; the video SSRC keeps `sequence`.
    let mut audio_encoded = [0u8; 1275];
    getrandom::fill(&mut audio_encoded[..2]).map_err(|_| "Stream random initialization failed")?;
    let mut audio_sequence = u16::from_be_bytes([audio_encoded[0], audio_encoded[1]]);
    let mut audio_timestamp = 0u32;
    let group = dave_group(credentials.server)?;
    let _ready = video
        .as_ref()
        .map(|video| StreamReady::new(video.ready.clone()));
    let tls = tls_connector()?;
    emit(StreamStatus::Connecting);
    let mut ws = timeout(Duration::from_secs(15), open_socket(&url, &tls))
        .await
        .map_err(|_| "Stream connection timed out")?
        .map_err(|_| "Stream connection failed")?;
    // Only stream-scoped credentials go to this validated endpoint.
    json_send(
        &mut ws,
        json!({"op":0,"d":{
            "server_id":credentials.server.to_string(),"user_id":credentials.user.to_string(),
            "session_id":credentials.session.as_str(),"token":credentials.token.as_str(),
            "video":true,"streams":if video.is_some(){vec![json!({"type":"video","rid":"100","quality":100})]}else{vec![]},
            "max_dave_protocol_version":1
        }}),
    )
    .await?;
    let mut dave = Dave::with_identity(credentials.user, None, group, identity)?;
    let mut encryption: Option<Encryption> = None;
    let mut secured_at: Option<Instant> = None;
    let mut udp: Option<UdpSocket> = None;
    let mut next_udp_ping = Instant::now();
    let mut udp_ping_sequence = 0;
    let mut udp_failures = UdpFailures::default();
    let mut discovering = false;
    let mut discovery_deadline = Instant::now();
    let mut next_discovery_probe = Instant::now();
    let mut audio_ssrc = 0u32;
    let mut video_ssrc = 0u32;
    let mut rtx_ssrc = 0u32;
    let mut random = [0; 4];
    getrandom::fill(&mut random).map_err(|_| "Stream random initialization failed")?;
    let mut sequence = u16::from_be_bytes([random[0], random[1]]);
    let mut rtx_sequence = u16::from_be_bytes([random[2], random[3]]);
    let mut history = crate::video::History::default();
    let mut rate = crate::video::Rate::new(
        video
            .as_ref()
            .map_or(250_000, |video| video.settings.bit_rate()),
        Instant::now(),
    );
    let mut heartbeat_ms = None;
    let mut heartbeat_at = Instant::now();
    let mut heartbeat_sent = Instant::now();
    let mut heartbeat_nonce = 0u64;
    let mut missed_acks = 0u8;
    let mut awaiting_ack = None;
    let mut seq_ack = -1i64;
    let mut deadline = Some(Instant::now() + Duration::from_secs(90));
    let mut announced = false;
    let mut waiting_announced = false;
    let mut awaiting_keyframe = true;
    let mut outgoing = crate::video::Pacer::new();
    let mut playout = crate::video_playout::Playout::default();
    let mut outgoing_keyframe = false;
    let mut signal_window = Instant::now();
    let mut signal_count = 0u16;
    let mut packet = [0u8; MAX_PACKET + 1];
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut video_tick = tokio::time::interval(Duration::from_millis(8));
    video_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        // A transition must discard the rest of an access unit encrypted with the old
        // epoch before any further packet is sent, including between paced batches.
        if !announced
            || !dave.ready
            || dave.transitioning()
            || !dave.session.is_ready()
            || video
                .as_ref()
                .is_none_or(|video| !video.ready.load(Ordering::Acquire))
        {
            outgoing.clear();
            history.clear();
            outgoing_keyframe = false;
        }
        if !announced || !dave.ready || dave.transitioning() || !dave.session.is_ready() {
            mixer.clear();
            sync.clear();
            if playout.clear() {
                receivers.require_all_keyframes();
            }
        }
        if outgoing.stale(Instant::now()) {
            outgoing.clear();
            history.clear();
            outgoing_keyframe = false;
            awaiting_keyframe = true;
            stats.dropped(1);
            if let Some(video) = &mut video {
                for _ in 0..video.frames.len() {
                    if video.frames.try_recv().is_ok() {
                        stats.dropped(1);
                    }
                }
                video.keyframe.store(true, Ordering::Release);
            }
        }
        if let Some(decoder) = &decoder {
            playout.set_decode_lead(Duration::from_micros(
                decoder.counters.decode_us.load(Ordering::Relaxed) + 3000,
            ));
        }
        tokio::select! {
            _ = tokio::time::sleep_until(outgoing.deadline), if !outgoing.is_empty() || history.has_pending() => {
                let crypto = encryption.as_mut().ok_or("Missing stream transport key")?;
                let socket = udp.as_ref().ok_or("Missing stream UDP socket")?;
                let now = Instant::now();
                if history.has_pending()
                    && outgoing.allow_repair(now, rate.target)
                    && let Some(packet) = history.repair(rtx_ssrc, &mut rtx_sequence, now)
                {
                    // The original DAVE ciphertext is reused; the transport nonce is always fresh.
                    let sealed = crypto.seal(&packet.header, &packet.payload)?;
                    udp_failures.send(socket, &sealed, "Stream retransmission failed")?;
                    stats.bytes(sealed.len());
                }
                for packet in outgoing.next_batch(now, rate.target) {
                    let sealed = crypto.seal(&packet.header, &packet.payload)?;
                    udp_failures.send(socket, &sealed, "Stream UDP send failed")?;
                    stats.bytes(sealed.len());
                    if rtx_ssrc != 0 {
                        history.remember(packet, now);
                    }
                }
                if outgoing.is_empty() && outgoing_keyframe {
                    if awaiting_keyframe {
                        emit(StreamStatus::Ready);
                    }
                    awaiting_keyframe = false;
                }
            }
            _ = async {
                match playout.deadline() {
                    Some(deadline) => tokio::time::sleep_until(Instant::from_std(deadline)).await,
                    None => std::future::pending().await,
                }
            } => {
                if !announced || !dave.ready || dave.transitioning() || encryption.is_none() {
                    if playout.clear() {
                        receivers.require_all_keyframes();
                    }
                    continue;
                }
                match playout.pop_timed(std::time::Instant::now()) {
                    Ok(Some((frame, _presentation))) => {
                        let user = frame.user;
                        if !dave.contains(user) {
                            playout.clear();
                            continue;
                        }
                        if let Some(decoder) = &decoder && !crate::video_receive::offer(decoder, frame)? {
                            stats.dropped(1);
                            playout.clear();
                            receivers.require_keyframe(user);
                        }
                    }
                    Err(user) => receivers.require_keyframe(user),
                    Ok(None) => {}
                }
            }
            _ = video_tick.tick(), if decoder.is_some() => {
                let now = Instant::now();
                let secure = dave.ready && dave.session.is_ready() && !dave.transitioning() && encryption.is_some() && !discovering;
                if secure {
                    stats.dropped(receive_stream_video(&mut receivers, &mut playout, &mut sync, &mut dave, None));
                    if let Some(crypto) = encryption.as_mut() && let Some(socket) = &udp {
                        for (header, body) in receivers.nacks(audio_ssrc, now.into_std()) {
                            udp_failures.send(socket, &crypto.seal_rtcp(&header, &body)?, "Stream NACK send failed")?;
                        }
                    }
                } else if playout.clear() {
                    receivers.require_all_keyframes();
                }
                stats.dropped(playout.take_discarded());
            }
            _ = tick.tick() => {
                let now = Instant::now();
                history.expire(now);
                if deadline.is_some_and(|at| now >= at) {
                    return Err(negotiation_timeout(heartbeat_ms.is_some(), udp.is_some(), encryption.is_some(), &dave, false));
                }
                if discovering {
                    if now >= discovery_deadline {
                        return Err("Discord stream UDP discovery timed out");
                    }
                    // UDP is lossy: repeat the probe until the reply arrives.
                    if now >= next_discovery_probe && let Some(socket) = &udp {
                        let _ = socket.try_send(&discovery_request(audio_ssrc));
                        next_discovery_probe = now + crate::transport::DISCOVERY_RETRY;
                    }
                }
                if !discovering && now >= next_udp_ping && let Some(socket) = &udp {
                    udp_keepalive(socket, &mut udp_failures, &mut udp_ping_sequence)?;
                    next_udp_ping = now + Duration::from_secs(5);
                }
                if let Some(interval) = heartbeat_ms && now >= heartbeat_at {
                    if awaiting_ack.is_some() {
                        missed_acks += 1;
                        if missed_acks >= 2 {
                            return Err("Discord stream heartbeat was not acknowledged");
                        }
                    }
                    heartbeat_nonce = heartbeat_nonce.wrapping_add(1);
                    json_send(&mut ws, json!({"op":3,"d":{"t":heartbeat_nonce,"seq_ack":seq_ack}})).await?;
                    awaiting_ack = Some(heartbeat_nonce);
                    heartbeat_sent = now;
                    heartbeat_at = now + Duration::from_millis(interval);
                }
                if secured_at.is_some_and(|at| now >= at + PEER_GRACE) && !discovering && dave.should_wait_for_peer() {
                    dave.enter_sole_member_waiting()?;
                }
                let waiting = dave.waiting && !dave.transitioning() && encryption.is_some() && !discovering;
                if waiting {
                    deadline = None;
                }
                if waiting != waiting_announced {
                    emit(if waiting { StreamStatus::WaitingForPeer } else { StreamStatus::Securing });
                    waiting_announced = waiting;
                }
                let secure = dave.ready && dave.session.is_ready() && !dave.transitioning() && encryption.is_some() && !discovering;
                // A rekey can begin after initial readiness cleared the allocation deadline.
                if !secure && !waiting {
                    deadline.get_or_insert(now + Duration::from_secs(30));
                }
                if secure && let Some(video) = &video && let Some(target) = rate.tick(now) {
                    video.bitrate.store(target, Ordering::Release);
                }
                if secure && !announced {
                    invalidate_stream(&mut video, &mut share_audio);
                    if let Some(video) = &video {
                        if let Some(event) = soundshare_announcement(&mut share_audio, audio_ssrc) {
                            json_send(&mut ws, event).await?;
                        }
                        json_send(&mut ws, video_announcement(audio_ssrc, video_ssrc, rtx_ssrc, &video.settings)).await?;
                        awaiting_keyframe = true;
                        video.keyframe.store(true, Ordering::Release);
                        video.ready.store(true, Ordering::Release);
                    } else {
                        json_send(&mut ws, json!({"op":12,"d":{"audio_ssrc":audio_ssrc,"video_ssrc":0,"rtx_ssrc":0,"streams":[]}})).await?;
                        json_send(&mut ws, stream_sink_wants(&receivers)).await?;
                        next_sink_wants = now + SINK_WANTS_INTERVAL;
                        emit(StreamStatus::Ready);
                    }
                    announced = true;
                    deadline = None;
                }
                if !secure && announced {
                    announced = false;
                    awaiting_keyframe = true;
                    invalidate_stream(&mut video, &mut share_audio);
                    emit(StreamStatus::Securing);
                }
                if let Some(audio) = &audio {
                    if now.saturating_duration_since(receive_tick) >= Duration::from_millis(80) {
                        mixer.clear();
                        sync.clear();
                        if playout.clear() {
                            receivers.require_all_keyframes();
                        }
                    }
                    receive_tick = now;
                    if secure {
                        if let Some(frame) = mixer.pop_timed(&mut sync, now.into_std()) {
                            // A full call queue drops this frame rather than stalling the clock.
                            let _ = audio.try_send(frame);
                        }
                    } else {
                        mixer.clear();
                        sync.clear();
                    }
                }
                if !secure {
                    sync.clear();
                }
                sync.retain(|user, source, rate| dave.contains(user) && if rate == 48_000 {
                    mixer.user(source) == Some(user)
                } else {
                    receivers.owner(source) == Some(user)
                });
                if !secure {
                    if playout.clear() {
                        receivers.require_all_keyframes();
                    }
                }
                stats.dropped(playout.take_discarded());
                let stalled = watch.tick(&mut receivers, decoder.as_ref(), now);
                if decoder.is_some() && now >= next_receive_stats {
                    let outcomes = receivers.take_stats();
                    if secure && stalled {
                        log::warn!("Go Live video stalled in the last 10 s: {rejected_video} rejected H264/RTX packets, {routed_video} routed packets ({} unknown SSRC), {} incomplete pictures, {} complete before DAVE",
                            outcomes.unknown_ssrc, outcomes.incomplete, outcomes.complete);
                    }
                    rejected_video = 0;
                    routed_video = 0;
                    next_receive_stats = now + Duration::from_secs(10);
                }
                // A viewer's subscription lapses silently and video stops with no loss to
                // observe; refresh the sink wants while watching, and sooner while stalled.
                if secure && announced && video.is_none() && now >= next_sink_wants {
                    json_send(&mut ws, stream_sink_wants(&receivers)).await?;
                    next_sink_wants = now + if stalled { SINK_WANTS_STALLED_INTERVAL } else { SINK_WANTS_INTERVAL };
                }
                if secure && announced && video.is_none() && now >= next_receive_report {
                    receive_reports.retain(|source| receivers.has_source(source));
                    let (header, body) = receive_reports.report(audio_ssrc, now.into_std());
                    let crypto = encryption.as_mut().ok_or("Missing stream transport key")?;
                    let socket = udp.as_ref().ok_or("Missing stream UDP socket")?;
                    udp_failures.send(socket, &crypto.seal_rtcp(&header, &body)?, "Stream reception report failed")?;
                    next_receive_report = now + Duration::from_secs(1);
                }
                if secure && announced && video.is_none() && now >= next_transport_feedback {
                    let crypto = encryption.as_mut().ok_or("Missing stream transport key")?;
                    let socket = udp.as_ref().ok_or("Missing stream UDP socket")?;
                    // Bound feedback rate, datagram size and work per media-loop tick.
                    for _ in 0..2 {
                        let Some(report) = transport_feedback.report(audio_ssrc, now.into_std()) else {
                            break;
                        };
                        udp_failures.send(socket, &crypto.seal_rtcp(&report.header, &report.body)?, "Stream transport feedback failed")?;
                    }
                    next_transport_feedback = now + Duration::from_millis(100);
                }
                if secure && let Some(lost) = &lost && let Some(crypto) = encryption.as_mut() && let Some(socket) = &udp {
                    receivers.absorb(lost);
                    for media in receivers.take_keyframe_requests(now.into_std()) {
                        let (header, body) = pli(audio_ssrc, media);
                        udp_failures.send(socket, &crypto.seal_rtcp(&header, &body)?, "Stream RTCP send failed")?;
                        stats.keyframe_request();
                    }
                }
                if let Some(shared) = &mut share_audio
                    && let Some(video) = video.as_mut()
                    && let Some(source) = video.audio.as_mut()
                    && let Some(frame) = shared.next(source, video.audio_epoch.load(Ordering::Acquire), secure && video.ready.load(Ordering::Acquire), Instant::now())
                {
                    if !shared.speaking {
                        shared.encoder.reset_state().map_err(|_| "Stream audio encoder reset failed")?;
                        json_send(&mut ws, json!({"op":5,"d":{"speaking":2,"delay":0,"ssrc":audio_ssrc}})).await?;
                        shared.speaking = true;
                    }
                    let length = shared.encoder.encode_float(&frame, &mut audio_encoded).map_err(|_| "Stream audio encoding failed")?;
                    let data = dave.session.encrypt_opus(&audio_encoded[..length]).map_err(|_| "DAVE stream audio encryption failed")?.into_owned();
                    let header = crate::crypto::rtp_header(audio_sequence, audio_timestamp, audio_ssrc);
                    let crypto = encryption.as_mut().ok_or("Missing stream transport key")?;
                    let socket = udp.as_ref().ok_or("Missing stream UDP socket")?;
                    udp_failures.send(socket, &crypto.seal_soundshare(&header, &data)?, "Stream audio UDP send failed")?;
                    audio_sequence = audio_sequence.wrapping_add(1);
                }
                audio_timestamp = audio_timestamp.wrapping_add(960);
            }
            frame = async {
                match video.as_mut() {
                    Some(video) => video.frames.recv().await,
                    None => std::future::pending().await,
                }
            }, if outgoing.is_empty() => {
                let Some(frame) = frame else {
                    // Capture ended; its reason was recorded before the queue closed.
                    let failure = video.as_ref().and_then(|video| video.failure.get().copied());
                    return Err(failure.unwrap_or("Screen capture stopped"));
                };
                if frame.data.len() > 2 * 1024 * 1024 {
                    return Err("Encoded stream frame exceeds the sharing limit");
                }
                let secure = announced && dave.ready && dave.session.is_ready() && !dave.transitioning() && encryption.is_some() && !discovering && video.as_ref().is_some_and(|video| video.ready.load(Ordering::Acquire));
                if !secure {
                    stats.dropped(1);
                    awaiting_keyframe = true;
                    invalidate_stream(&mut video, &mut share_audio);
                    continue;
                }
                if awaiting_keyframe && !frame.keyframe {
                    stats.dropped(1);
                    if let Some(video) = &video {
                        video.keyframe.store(true, Ordering::Release);
                    }
                    continue;
                }
                let normalized = crate::video_sps::normalize(&frame.data)?;
                let encrypted = dave.session.encrypt(davey::MediaType::VIDEO, davey::Codec::H264, &normalized).map_err(|_| "DAVE H264 encryption failed")?;
                let packets = crate::video::packetize(&encrypted, &mut sequence, frame.timestamp, video_ssrc)?;
                outgoing.queue(packets, Instant::now());
                outgoing_keyframe = frame.keyframe;
                stats.frame();
            }
            change = async {
                match changes.as_mut() {
                    Some(changes) => changes.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(settings) = change else {
                    changes = None;
                    continue;
                };
                let Some(video) = video.as_mut() else { continue };
                let before = std::mem::replace(&mut video.settings, settings);
                // Starts at the new quality's rate, as a new stream does.
                rate = crate::video::Rate::new(settings.bit_rate(), Instant::now());
                video.bitrate.store(rate.target, Ordering::Release);
                if settings.audio != before.audio {
                    share_audio = share_encoder(settings.audio)?;
                }
                // Announced already: what changed is announced again (an unannounced stream
                // announces it once secure).
                if announced && (settings.width, settings.height, settings.fps) != (before.width, before.height, before.fps) {
                    json_send(&mut ws, video_announcement(audio_ssrc, video_ssrc, rtx_ssrc, &settings)).await?;
                }
            }
            result = async {
                match &udp {
                    Some(socket) => socket.recv(&mut packet).await,
                    None => std::future::pending().await,
                }
            } => {
                let length = match result {
                    Ok(length) => length,
                    Err(error) if transient_receive(&error) => continue,
                    Err(_) => return Err("Stream UDP receive failed"),
                };
                let received_at = Instant::now().into_std();
                if discovering {
                    // A stray or duplicate datagram before the reply is not the reply.
                    let Ok((address, port)) = discovery(&packet[..length], audio_ssrc) else {
                        continue;
                    };
                    json_send(&mut ws, json!({"op":1,"d":{"protocol":"udp","data":{"address":address.to_string(),"port":port,"mode":MODE},"codecs":stream_codecs(video.is_some(),decoder.is_some())}})).await?;
                    discovering = false;
                    continue;
                }
                if length > MAX_PACKET {
                    continue;
                }
                let Some(crypto) = &encryption else { continue };
                if let Some(video) = &video && let Some(feedback) = crypto.feedback(&packet[..length], video_ssrc) {
                    if announced && dave.ready && !dave.transitioning() && video.ready.load(Ordering::Acquire) {
                        let now = Instant::now();
                        rate.observe(feedback.loss, feedback.bitrate);
                        if now >= next_feedback_log {
                            log::info!(
                                "go live feedback: loss={:?} remb={:?} target={}bps ({}x{} {}fps)",
                                feedback.loss,
                                feedback.bitrate,
                                rate.target,
                                video.settings.width,
                                video.settings.height,
                                video.settings.fps,
                            );
                            next_feedback_log = now + Duration::from_secs(10);
                        }
                        let missing = if rtx_ssrc != 0 {
                            history.request(&feedback.nacks, now)
                        } else {
                            !feedback.nacks.is_empty()
                        };
                        if feedback.keyframe || missing {
                            stats.keyframe_request();
                        }
                        if (feedback.keyframe || missing) && now >= next_keyframe {
                            video.keyframe.store(true, Ordering::Release);
                            next_keyframe = now + Duration::from_millis(500);
                        }
                    }
                    continue;
                }
                if video.is_none() && let Some(control) = crypto.open_rtcp(&packet[..length]) {
                    let now = Instant::now().into_std();
                    for report in receive_reports.sender_reports(&control, now) {
                        sync.sender_report(report, now);
                    }
                    continue;
                }
                let Some(rtp) = crypto.open(&packet[..length]) else {
                    if decoder.is_some() && length >= 12 && matches!(packet[1] & 0x7f, H264_PAYLOAD_TYPE | RTX_PAYLOAD_TYPE) {
                        rejected_video += 1;
                    }
                    continue;
                };
                // Transport-wide feedback reports every authenticated arrival whatever the
                // DAVE state: a packet that arrived during an epoch change or re-announcement
                // still arrived, and reporting it missing looks like congestion to the
                // sender's bandwidth estimate (which then lowers the stream's quality).
                if video.is_none() && let Some(sequence) = rtp.transport_sequence {
                    transport_feedback.receive(sequence, received_at);
                }
                if !dave.ready {
                    continue;
                }
                // Authenticated network probes never reach media decoding.
                if rtp.payload_type == crate::crypto::PROBE_PAYLOAD_TYPE {
                    continue;
                }
                if rtp.payload_type == crate::crypto::OPUS_PAYLOAD_TYPE {
                    if audio.is_none() {
                        continue;
                    }
                    let Some(user) = mixer.user(rtp.ssrc) else { continue };
                    if !dave.contains(user) {
                        continue;
                    }
                    let Ok(opus) = dave.session.decrypt(user, davey::MediaType::AUDIO, &rtp.payload) else {
                        continue;
                    };
                    mixer.push(rtp.ssrc, rtp.sequence, rtp.timestamp, opus, &mut sync, Instant::now().into_std());
                    continue;
                }
                if decoder.is_none() {
                    continue;
                }
                let Some(rtp) = stream_video_packet(&mut receivers, rtp) else { continue };
                routed_video += 1;
                if video.is_none() && receivers.has_source(rtp.ssrc) {
                    stats.bytes(length);
                    receive_reports.receive(rtp.ssrc, rtp.sequence, rtp.timestamp, received_at);
                }
                receivers.orient(rtp.ssrc, rtp.sequence, rtp.rotation);
                let first = receivers.push_timed(rtp.ssrc, rtp.sequence, rtp.timestamp, rtp.marker, &rtp.payload);
                stats.dropped(receive_stream_video(&mut receivers, &mut playout, &mut sync, &mut dave, first));
            }
            event = ws.next() => {
                let event = match event {
                    Some(Ok(event)) => event,
                    _ => return Err("Discord stream connection lost"),
                };
                if signal_window.elapsed() > Duration::from_secs(1) {
                    signal_window = Instant::now();
                    signal_count = 0;
                }
                signal_count += 1;
                if signal_count > 256 {
                    return Err("Stream signaling exceeded the bounded processing rate");
                }
                match event {
                    Message::Text(text) => {
                        let mut event: Value = serde_json::from_str(&text).map_err(|_| "Invalid stream JSON")?;
                        if let Some(seq) = event["seq"].as_i64() {
                            seq_ack = seq;
                        }
                        let op = number(&event, "op")?;
                        let data = &mut event["d"];
                        match op {
                            8 => {
                                let interval = data["heartbeat_interval"].as_f64().filter(|v| v.is_finite() && *v >= 100. && *v <= 120_000.).ok_or("Invalid stream heartbeat")? as u64;
                                heartbeat_ms = Some(interval.min(5000));
                                heartbeat_at = Instant::now();
                            }
                            6 => {
                                let nonce = data["t"].as_u64();
                                if acknowledges(awaiting_ack, missed_acks, nonce) {
                                    if nonce == awaiting_ack {
                                        let rtt = Instant::now().saturating_duration_since(heartbeat_sent);
                                        emit(StreamStatus::Ping(u32::try_from(rtt.as_millis()).unwrap_or(u32::MAX)));
                                    }
                                    awaiting_ack = None;
                                    missed_acks = 0;
                                }
                            }
                            2 => {
                                if udp.is_some() {
                                    return Err("Unexpected stream transport replacement");
                                }
                                audio_ssrc = u32::try_from(number(data, "ssrc")?).ok().filter(|ssrc| *ssrc != 0).ok_or("Invalid stream SSRC")?;
                                if video.is_some() {
                                    let stream = data["streams"].as_array().and_then(|v| v.first()).ok_or("Discord did not assign a stream SSRC")?;
                                    video_ssrc = u32::try_from(number(stream, "ssrc")?).map_err(|_| "Invalid stream video SSRC")?;
                                    rtx_ssrc = stream.get("rtx_ssrc").map(|value| value.as_u64().and_then(|value| u32::try_from(value).ok()).ok_or("Invalid stream retransmission SSRC")).transpose()?.unwrap_or(0);
                                    if video_ssrc == 0 || video_ssrc == audio_ssrc || (rtx_ssrc != 0 && (rtx_ssrc == video_ssrc || rtx_ssrc == audio_ssrc)) {
                                        return Err("Invalid stream video SSRC assignment");
                                    }
                                }
                                let address: IpAddr = data["ip"].as_str().ok_or("Missing stream server address")?.parse().map_err(|_| "Invalid stream server address")?;
                                if !public_ip(address) && !(cfg!(test) && allow_loopback && address.is_loopback()) {
                                    return Err("Stream server advertised a nonpublic address");
                                }
                                let port = u16::try_from(number(data, "port")?).ok().filter(|port| *port > 0).ok_or("Invalid stream server port")?;
                                if !data["modes"].as_array().is_some_and(|m| m.iter().any(|mode| mode.as_str() == Some(MODE))) {
                                    return Err("Required stream transport encryption is unavailable");
                                }
                                let socket = UdpSocket::bind(if address.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await.map_err(|_| "Could not bind stream UDP socket")?;
                                enlarge_buffers(&socket);
                                socket.connect(SocketAddr::new(address, port)).await.map_err(|_| "Could not connect stream UDP socket")?;
                                socket.send(&discovery_request(audio_ssrc)).await.map_err(|_| "Stream UDP discovery failed")?;
                                udp = Some(socket);
                                discovering = true;
                                discovery_deadline = Instant::now() + Duration::from_secs(8);
                                next_discovery_probe = Instant::now() + crate::transport::DISCOVERY_RETRY;
                                emit(StreamStatus::Discovering);
                            }
                            4 => {
                                if encryption.is_some() || udp.is_none() || discovering {
                                    return Err("Unexpected stream session description");
                                }
                                if !h264_selected(data) {
                                    return Err("Discord selected an unavailable stream codec");
                                }
                                if data["mode"].as_str() != Some(MODE) || data["dave_protocol_version"].as_u64() != Some(1) {
                                    return Err("Discord did not negotiate encrypted stream media");
                                }
                                let values = data["secret_key"].take();
                                let values = values.as_array().ok_or("Missing stream transport key")?;
                                if values.len() != 32 {
                                    return Err("Invalid stream transport key");
                                }
                                let mut key = Zeroizing::new([0; 32]);
                                for (out, value) in key.iter_mut().zip(values) {
                                    *out = value.as_u64().and_then(|value| u8::try_from(value).ok()).ok_or("Invalid stream transport key")?;
                                }
                                encryption = Some(Encryption::new(&key));
                                secured_at = Some(Instant::now());
                                send(&mut ws, Message::Binary(dave.key_package()?.into())).await?;
                                emit(StreamStatus::Securing);
                            }
                            14 => {
                                if encryption.is_none() {
                                    return Err("Stream codec update preceded session description");
                                }
                                if data.get("video_codec").is_some() && !h264_selected(data) {
                                    return Err("Discord selected an unavailable stream codec");
                                }
                            }
                            11 => {
                                let ids = data["user_ids"].as_array().ok_or("Missing stream participants")?;
                                if ids.len() > crate::crypto::MAX_PARTICIPANTS {
                                    return Err("Too many stream participants");
                                }
                                let ids = ids.iter().map(|value| value.as_str().and_then(|value| value.parse().ok()).filter(|id| *id != 0).ok_or("Malformed stream participant")).collect::<Result<Vec<_>, _>>()?;
                                let was_ready = dave.ready;
                                if dave.connect(&ids)? {
                                    if was_ready {
                                        dave.ready = true;
                                    } else {
                                        deadline = Some(Instant::now() + Duration::from_secs(90));
                                        announced = false;
                                        awaiting_keyframe = true;
                                        invalidate_stream(&mut video, &mut share_audio);
                                    }
                                }
                            }
                            5 => {
                                let user = id(data, "user_id")?;
                                if user != credentials.user && audio.is_some() && dave.contains(user) {
                                    let value = u32::try_from(number(data, "ssrc")?).map_err(|_| "Invalid stream SSRC")?;
                                    mixer.announce(user, value)?;
                                }
                            }
                            12 => {
                                let user = id(data, "user_id")?;
                                if user != credentials.user && dave.contains(user) {
                                    if let Some(decoder) = decoder.as_ref() {
                                        let previous: Vec<_> = receivers.media_sources().collect();
                                        announce_video(&mut receivers, decoder, user, data)?;
                                        // A sender can appear after the initial wildcard subscription.
                                        if receivers.media_sources().ne(previous) {
                                            next_sink_wants = Instant::now();
                                        }
                                    }
                                    if audio.is_some() && let Some(value) = data["audio_ssrc"].as_u64().and_then(|v| u32::try_from(v).ok()).filter(|v| *v != 0) {
                                        mixer.announce(user, value)?;
                                    }
                                }
                            }
                            13 => {
                                let user = id(data, "user_id")?;
                                receivers.remove(user);
                                if let Some(decoder) = decoder.as_ref() {
                                    remove_decoder(decoder, user);
                                }
                                mixer.remove(user);
                                let was_group_member = dave.is_group_member(user);
                                let was_ready = dave.ready;
                                if dave.disconnect(user)? {
                                    if dave.alone() {
                                        announced = false;
                                        awaiting_keyframe = true;
                                        invalidate_stream(&mut video, &mut share_audio);
                                        dave.enter_sole_member_waiting()?;
                                        deadline = None;
                                    } else if was_group_member {
                                        deadline = Some(Instant::now() + Duration::from_secs(30));
                                        announced = false;
                                        awaiting_keyframe = true;
                                        invalidate_stream(&mut video, &mut share_audio);
                                    } else if was_ready {
                                        dave.ready = true;
                                        deadline = None;
                                    }
                                }
                            }
                            21 => {
                                if number(data, "protocol_version")? != 1 {
                                    return Err("Discord requested a stream encryption downgrade");
                                }
                                announced = false;
                                awaiting_keyframe = true;
                                invalidate_stream(&mut video, &mut share_audio);
                                let id = transition(data)?;
                                dave.prepare_protocol(id);
                                if id == 0 {
                                    if dave.session.is_ready() {
                                        dave.execute(0)?;
                                    } else if dave.alone() {
                                        dave.enter_sole_member_waiting()?;
                                        deadline = None;
                                    } else {
                                        dave.pending_protocol = None;
                                        dave.ready = false;
                                    }
                                } else {
                                    json_send(&mut ws, json!({"op":23,"d":{"transition_id":id}})).await?;
                                }
                            }
                            22 => dave.execute(transition(data)?)?,
                            24 => {
                                if number(data, "protocol_version")? != 1 {
                                    return Err("Unsupported stream DAVE version");
                                }
                                if number(data, "epoch")? == 1 {
                                    announced = false;
                                    awaiting_keyframe = true;
                                    invalidate_stream(&mut video, &mut share_audio);
                                    dave.reinitialize()?;
                                    send(&mut ws, Message::Binary(dave.key_package()?.into())).await?;
                                }
                            }
                            // Watching a stream receives signaling the sender never does; unknown
                            // opcodes are ignored under the bounded rate above, never fatal.
                            _ => {}
                        }
                    }
                    Message::Binary(bytes) => {
                        if bytes.len() < 3 {
                            return Err("Truncated stream DAVE signaling");
                        }
                        seq_ack = i64::from(u16::from_be_bytes([bytes[0], bytes[1]]));
                        match bytes[2] {
                            25 => dave.session.set_external_sender(&bytes[3..]).map_err(|_| "Stream DAVE external sender validation failed")?,
                            27 => {
                                if let Some(response) = dave.proposals(&bytes[3..])? {
                                    send(&mut ws, Message::Binary(response.into())).await?;
                                }
                            }
                            29 | 30 => {
                                announced = false;
                                awaiting_keyframe = true;
                                invalidate_stream(&mut video, &mut share_audio);
                                match dave.group_changed(bytes[2], &bytes[3..]) {
                                    Ok(id) => {
                                        if id != 0 {
                                            json_send(&mut ws, json!({"op":23,"d":{"transition_id":id}})).await?;
                                        }
                                    }
                                    Err(_) => {
                                        if bytes.len() < 5 {
                                            return Err("Truncated stream DAVE transition");
                                        }
                                        let id = u16::from_be_bytes([bytes[3], bytes[4]]);
                                        json_send(&mut ws, json!({"op":31,"d":{"transition_id":id}})).await?;
                                        dave.reset()?;
                                        send(&mut ws, Message::Binary(dave.key_package()?.into())).await?;
                                    }
                                }
                            }
                            _ => return Err("Unsupported stream DAVE opcode"),
                        }
                    }
                    Message::Ping(data) => send(&mut ws, Message::Pong(data)).await?,
                    Message::Close(_) => return Err("Discord stream connection closed"),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;

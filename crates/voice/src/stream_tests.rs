// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit a0e72cc,
// file `crates/discord-voice/src/test_stream.rs` and the stream tests of `transport.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//! Device-free Go Live sender/viewer integration; no Discord connection or capture device.
use super::*;
use crate::{
    crypto::Encryption,
    screen::{AudioChunk, EncodedFrame, Settings, SourceId, Video},
    test_mls::Delivery,
    video_receive::Output,
};
use futures_util::SinkExt;
use std::sync::{
    OnceLock,
    atomic::{AtomicU32, AtomicU64},
};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;

type TestSocket = WebSocketStream<TcpStream>;

async fn event(ws: &mut TestSocket, value: Value) {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn message(ws: &mut TestSocket) -> Message {
    loop {
        let message = ws.next().await.unwrap().unwrap();
        if let Message::Text(text) = &message {
            let value: Value = serde_json::from_str(text).unwrap();
            if value["op"] == 3 {
                event(ws, json!({"op":6,"d":{"t":value["d"]["t"]}})).await;
                continue;
            }
        }
        return message;
    }
}

async fn connect(
    listener: &TcpListener,
    delivery: &Delivery,
    user: u64,
) -> (TestSocket, UdpSocket, SocketAddr, Vec<u8>, bool) {
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let identify = message(&mut ws).await;
    let identify: Value = serde_json::from_str(identify.to_text().unwrap()).unwrap();
    assert_eq!(identify["op"], 0);
    assert_eq!(identify["d"]["user_id"], user.to_string());
    assert_eq!(identify["d"]["server_id"], "4");
    assert_eq!(identify["d"]["video"], true);
    assert_eq!(identify["d"]["max_dave_protocol_version"], 1);
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    event(&mut ws, json!({"op":8,"d":{"heartbeat_interval":5000}})).await;
    event(&mut ws, json!({"op":2,"d":{"ssrc":40+user,"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"modes":[MODE],"streams":[{"ssrc":50+user}]}})).await;
    let mut probe = [0; 74];
    let (length, client) = udp.recv_from(&mut probe).await.unwrap();
    assert_eq!(length, 74);
    probe[..4].copy_from_slice(&[0, 2, 0, 70]);
    probe[8..17].copy_from_slice(b"127.0.0.1");
    probe[72..].copy_from_slice(&client.port().to_be_bytes());
    udp.send_to(&probe, client).await.unwrap();
    let selected = message(&mut ws).await;
    let selected: Value = serde_json::from_str(selected.to_text().unwrap()).unwrap();
    assert_eq!(selected["op"], 1);
    assert_eq!(selected["d"]["codecs"][0]["payload_type"], 120);
    let codecs = selected["d"]["codecs"].as_array().unwrap();
    let h264 = codecs.iter().find(|codec| codec["name"] == "H264").unwrap();
    assert_eq!(h264["payload_type"], 101);
    assert_eq!(h264["rtx_payload_type"], 102);
    assert_eq!(h264["encode"], user == 1);
    assert_eq!(h264["decode"], user == 2);
    ws.send(Message::Binary(
        [&[0, 1, 25], delivery.external.as_slice()].concat().into(),
    ))
    .await
    .unwrap();
    event(&mut ws, json!({"op":11,"d":{"user_ids":["1","2"]}})).await;
    event(&mut ws, json!({"op":4,"d":{"mode":MODE,"secret_key":vec![7;32],"dave_protocol_version":1,"video_codec":"H264"}})).await;
    let mut soundshare = false;
    let package = loop {
        match message(&mut ws).await {
            Message::Binary(package) => break package.to_vec(),
            Message::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(value["op"], 5);
                soundshare |= value["d"]["speaking"] == 2;
            }
            other => panic!("Unexpected negotiation frame: {other:?}"),
        }
    };
    assert_eq!(package[0], 26);
    (ws, udp, client, package, soundshare)
}

fn credentials(user: u64) -> StreamCredentials {
    StreamCredentials {
        user,
        server: 4,
        session: Zeroizing::new("synthetic-session".into()),
        token: Zeroizing::new("synthetic-token".into()),
    }
}

#[test]
fn stream_dave_group_follows_the_rtc_server() {
    assert_eq!(dave_group(4), Ok(3));
    assert!(dave_group(0).is_err() && dave_group(1).is_err());
    let codecs = stream_codecs(true, false);
    assert_eq!(codecs.len(), 2);
    assert_eq!(codecs[1]["encode"], true);
    assert!(h264_selected(&json!({"video_codec":"h264"})));
    assert!(!h264_selected(&json!({"video_codec":"H265"})));
    assert!(!h264_selected(&json!({})));
}

#[test]
fn stream_wants_follow_primary_sources_only() {
    let mut receivers = Receivers::default();
    receivers.announce(1, 51).unwrap();
    receivers.announce_rtx(51, 52).unwrap();
    receivers.announce(1, 53).unwrap();
    assert_eq!(stream_sink_wants(&receivers)["d"], json!({"any":100,"51":100,"53":100}));
    receivers.retain_user_sources(1, &[53]);
    assert_eq!(stream_sink_wants(&receivers)["d"], json!({"any":100,"53":100}));
}

#[tokio::test]
async fn local_stream_sender_and_viewer_deliver_audio_and_video() {
    timeout(Duration::from_secs(20), exchange())
        .await
        .expect("Synthetic Go Live exchange timed out");
}

async fn exchange() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (frames_tx, frames) = tokio::sync::mpsc::channel(3);
    let (audio_tx, audio) = tokio::sync::mpsc::channel(4);
    let ready = Arc::new(AtomicBool::new(false));
    let keyframe = Arc::new(AtomicBool::new(true));
    let epoch = Arc::new(AtomicU64::new(0));
    let video = Video {
        settings: Settings {
            source: SourceId::Display(1),
            width: 320,
            height: 240,
            fps: 30,
            cursor: false,
            audio: true,
        },
        frames,
        ready: ready.clone(),
        keyframe: keyframe.clone(),
        bitrate: Arc::new(AtomicU32::new(4_000_000)),
        audio: Some(audio),
        audio_epoch: epoch.clone(),
        failure: Arc::new(OnceLock::new()),
        stats: Arc::default(),
    };
    let sender_url = url.clone();
    let (changes_tx, changes) = tokio::sync::mpsc::channel(1);
    let (sender_status, mut sender_statuses) = tokio::sync::mpsc::unbounded_channel();
    let sender = tokio::spawn(async move {
        run_stream(
            credentials(1),
            Identity::generate(),
            Some(video),
            None,
            None,
            move |status| {
                let _ = sender_status.send(status);
            },
            sender_url,
            true,
            Some(changes),
        )
        .await
    });
    let delivery = Delivery::new();
    let (mut send_ws, send_udp, send_addr, _, mut soundshare) =
        connect(&listener, &delivery, 1).await;
    let (playback_tx, playback_rx) = std::sync::mpsc::sync_channel(8);
    let sink = Output::new(|| {});
    let viewer_sink = sink.clone();
    let (viewer_status, mut viewer_statuses) = tokio::sync::mpsc::unbounded_channel();
    let viewer = tokio::spawn(async move {
        run_stream(
            credentials(2),
            Identity::generate(),
            None,
            Some(viewer_sink),
            Some(playback_tx),
            move |status| {
                let _ = viewer_status.send(status);
            },
            url,
            true,
            None,
        )
        .await
    });
    let (mut view_ws, view_udp, view_addr, package, _) = connect(&listener, &delivery, 2).await;
    // An external MLS Add needs only the existing group ID and epoch; both clients
    // negotiate their actual commit/welcome rather than receiving precomputed media keys.
    let mut group = Dave::new(1, Some(2), 3).unwrap();
    group
        .session
        .set_external_sender(&delivery.external)
        .unwrap();
    let proposal = delivery.add_proposal(&group, &package);
    send_ws
        .send(Message::Binary(
            [&[0, 2, 27], proposal.as_slice()].concat().into(),
        ))
        .await
        .unwrap();
    let committed = message(&mut send_ws).await.into_data();
    let (commit, welcome) = Delivery::split(&committed);
    send_ws
        .send(Message::Binary(
            [&[0, 3, 29, 0, 0], commit.as_slice()].concat().into(),
        ))
        .await
        .unwrap();
    view_ws
        .send(Message::Binary(
            [&[0, 3, 30, 0, 0], welcome.as_slice()].concat().into(),
        ))
        .await
        .unwrap();
    // Subscribe before the sender announces its video source.
    let receiver = message(&mut view_ws).await;
    let receiver: Value = serde_json::from_str(receiver.to_text().unwrap()).unwrap();
    assert_eq!(
        receiver,
        json!({"op":12,"d":{"audio_ssrc":42,"video_ssrc":0,"rtx_ssrc":0,"streams":[]}})
    );
    let subscription = message(&mut view_ws).await;
    let subscription: Value = serde_json::from_str(subscription.to_text().unwrap()).unwrap();
    assert_eq!(subscription, json!({"op":15,"d":{"any":100}}));
    loop {
        let announcement = message(&mut send_ws).await;
        let mut value: Value = serde_json::from_str(announcement.to_text().unwrap()).unwrap();
        if value["op"] == 5 {
            assert_eq!(value["d"]["speaking"], 2);
            soundshare = true;
        } else {
            assert_eq!(value["op"], 12);
            assert!(
                soundshare,
                "Soundshare must be announced before media capture starts"
            );
            assert_eq!(value["d"]["audio_ssrc"], 41);
            assert_eq!(value["d"]["video_ssrc"], 51);
            assert_eq!(value["d"]["streams"][0]["max_resolution"]["width"], 320);
            value["d"]["user_id"] = json!("1");
            event(&mut view_ws, value).await;
            break;
        }
    }
    // Forward video only once the viewer explicitly requests the announced source.
    let subscription = message(&mut view_ws).await;
    let subscription: Value = serde_json::from_str(subscription.to_text().unwrap()).unwrap();
    assert_eq!(subscription, json!({"op":15,"d":{"any":100,"51":100}}));
    // An SFU probe has authenticated transport timing, but no valid DAVE media.
    // Exercise the actual UDP -> extension -> feedback path without admitting it
    // to media reconstruction or the primary source's reception report.
    let probe_header = [0x90, 96, 0, 1, 0, 0, 0, 0, 0, 0, 0, 51, 0xbe, 0xde, 0, 1];
    let probe = {
        use chacha20poly1305::{
            KeyInit, XChaCha20Poly1305, XNonce,
            aead::{Aead, Payload},
        };
        let nonce = [0x74; 24];
        let mut wire = probe_header.to_vec();
        let mut actual_nonce = [0; 24];
        actual_nonce[..4].copy_from_slice(&nonce[..4]);
        wire.extend(
            XChaCha20Poly1305::new((&[7; 32]).into())
                .encrypt(
                    XNonce::from_slice(&actual_nonce),
                    Payload {
                        msg: &[0x51, 0xff, 0xfe, 0, 0xde, 0xad],
                        aad: &probe_header,
                    },
                )
                .unwrap(),
        );
        wire.extend_from_slice(&nonce[..4]);
        wire
    };
    view_udp.send_to(&probe, view_addr).await.unwrap();
    // Sender-only sessions must keep receiving authenticated RTCP feedback after
    // discovery. An unrelated media SSRC must not force a keyframe from RustCord's encoder.
    assert!(ready.load(Ordering::Acquire));
    keyframe.store(false, Ordering::Release);
    let mut feedback = Encryption::new(&[7; 32]);
    for (media, expected, deadline) in [(52, false, 40), (51, true, 1000)] {
        let (header, body) = pli(42, media);
        send_udp
            .send_to(&feedback.seal_rtcp(&header, &body).unwrap(), send_addr)
            .await
            .unwrap();
        let requested = timeout(Duration::from_millis(deadline), async {
            let mut poll = tokio::time::interval(Duration::from_millis(2));
            while !keyframe.load(Ordering::Acquire) {
                poll.tick().await;
            }
        })
        .await;
        assert_eq!(requested.is_ok(), expected, "PLI media SSRC {media}");
    }
    // A receive-only stream must maintain UDP even without outgoing media or
    // keyframe requests. Echo native pong packets before verifying media below.
    let mut ping = [0; MAX_PACKET + 1];
    let mut ping_sequence = 0u32;
    let mut reception_reports = 0;
    let mut transport_reports = 0;
    timeout(Duration::from_secs(8), async {
        while ping_sequence < 2 || transport_reports == 0 {
            tokio::select! {
                result = view_udp.recv_from(&mut ping) => {
                    let (length, address) = result.unwrap();
                    assert_eq!(address, view_addr);
                    if length != 8 {
                        let control = Encryption::new(&[7; 32]).open_rtcp(&ping[..length]).expect("Authenticated viewer control");
                        if control[1] == 201 {
                            reception_reports += 1;
                            assert_eq!(&control[..4], &[0x80, 201, 0, 1]);
                            assert_eq!(&control[4..8], &42u32.to_be_bytes());
                        }
                        if control[..2] == [0x8f, 205] {
                            transport_reports += 1;
                            assert_eq!(&control[4..8], &42u32.to_be_bytes());
                            assert_eq!(&control[8..16], &[0, 0, 0, 0, 0xff, 0xfe, 0, 1]);
                            assert_eq!(&control[20..22], &[0xd0, 0]);
                            assert!(length <= 1200);
                        }
                        continue;
                    }
                    assert_eq!(&ping[..4], &[0x13, 0x37, 0xca, 0xfe]);
                    ping_sequence += 1;
                    assert_eq!(&ping[4..8], &ping_sequence.to_le_bytes());
                    ping[..4].copy_from_slice(&[0x13, 0x37, 0xf0, 0x0d]);
                    view_udp.send_to(&ping[..8], view_addr).await.unwrap();
                }
                _ = message(&mut send_ws) => {},
                _ = message(&mut view_ws) => {},
            }
        }
    })
    .await
    .expect("Idle viewer stopped maintaining UDP");
    assert!(
        reception_reports > 0,
        "viewer sent no authenticated reception reports"
    );
    let mut encoder = openh264::encoder::Encoder::with_api_config(
        openh264::OpenH264API::from_source(),
        openh264::encoder::EncoderConfig::new(),
    )
    .unwrap();
    let source = openh264::formats::YUVBuffer::new(320, 240);
    let mut encoded = Vec::new();
    encoder.encode(&source).unwrap().write_vec(&mut encoded);
    assert!(crate::video_codec::is_keyframe(&encoded));
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let transport = Encryption::new(&[7; 32]);
    let mut packet = [0; MAX_PACKET + 1];
    let mut timestamp = 0;
    let mut heard = false;
    let mut audio_packets = 0;
    let mut video_packets = 0;
    let mut previous_audio: Option<(u16, u32)> = None;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                assert!(ready.load(Ordering::Acquire));
                let samples = (0..STREAM_AUDIO_FRAME).map(|i| ((i / 2) as f32 * if i % 2 == 0 { 0.06 } else { 0.1 }).sin() * 0.3).collect();
                let _ = audio_tx.try_send(AudioChunk { samples, epoch: epoch.load(Ordering::Acquire) });
                let _ = frames_tx.try_send(EncodedFrame { data: encoded.clone(), timestamp, keyframe: true });
                timestamp += 1800;
                while let Ok(frame) = playback_rx.try_recv() {
                    heard |= frame.samples.iter().any(|sample| sample.abs() > 0.01);
                }
                if heard && sink.latest().is_some() && audio_packets >= 3 {
                    break;
                }
            }
            result = send_udp.recv_from(&mut packet) => {
                let (length, address) = result.unwrap();
                assert_eq!(address, send_addr);
                if length == 8 {
                    assert_eq!(&packet[..4], &[0x13, 0x37, 0xca, 0xfe]);
                    continue;
                }
                let rtp = transport.open(&packet[..length]).expect("Authenticated RTP");
                match rtp.payload_type {
                    120 => {
                        assert_eq!(rtp.ssrc, 41);
                        assert_eq!(packet[0] & 0x10, 0x10);
                        assert_eq!(&packet[12..16], &[0xbe, 0xde, 0, 1]);
                        if let Some((sequence, timestamp)) = previous_audio {
                            assert_eq!(rtp.sequence, sequence.wrapping_add(1));
                            let elapsed = rtp.timestamp.wrapping_sub(timestamp);
                            assert!(elapsed > 0 && elapsed.is_multiple_of(960));
                        }
                        previous_audio = Some((rtp.sequence, rtp.timestamp));
                        audio_packets += 1;
                    }
                    101 => {
                        assert_eq!(rtp.ssrc, 51);
                        video_packets += 1;
                    }
                    other => panic!("Unexpected RTP payload type: {other}"),
                }
                view_udp.send_to(&packet[..length], view_addr).await.unwrap();
            }
            _ = message(&mut send_ws) => {},
            _ = message(&mut view_ws) => {},
        }
    }
    assert!(audio_packets > 0 && video_packets > 0);
    let picture = sink.latest().unwrap();
    assert_eq!(
        (picture.width, picture.height, picture.rgba.len()),
        (320, 240, 320 * 240 * 4)
    );
    // Another source and quality mid-stream: the same connection announces them again, with
    // the same SSRCs, and the capture's frames carry on.
    changes_tx
        .send(Settings { source: SourceId::Window(2), width: 640, height: 480, fps: 15, cursor: false, audio: false })
        .await
        .unwrap();
    let announcement = loop {
        let value: Value = serde_json::from_str(message(&mut send_ws).await.to_text().unwrap()).unwrap();
        if value["op"] == 12 {
            break value;
        }
        assert_eq!(value["op"], 5);
    };
    assert_eq!((announcement["d"]["audio_ssrc"].as_u64(), announcement["d"]["video_ssrc"].as_u64()), (Some(41), Some(51)));
    let stream = &announcement["d"]["streams"][0];
    assert_eq!((&stream["max_resolution"]["width"], &stream["max_resolution"]["height"], &stream["max_framerate"]), (&json!(640), &json!(480), &json!(15)));
    let new_timestamp = 90_000_000;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let _ = frames_tx.try_send(EncodedFrame { data: encoded.clone(), timestamp: new_timestamp, keyframe: true });
            }
            result = send_udp.recv_from(&mut packet) => {
                let (length, _) = result.unwrap();
                if length != 8 && transport.open(&packet[..length]).is_some_and(|rtp| rtp.payload_type == 101 && rtp.timestamp == new_timestamp) {
                    break;
                }
            }
        }
    }
    send_ws.close(None).await.unwrap();
    view_ws.close(None).await.unwrap();
    assert_eq!(
        sender.await.unwrap(),
        Err("Discord stream connection closed")
    );
    assert_eq!(
        viewer.await.unwrap(),
        Err("Discord stream connection closed")
    );
    // Both reached readiness and reported heartbeat round trips.
    let collect = |statuses: &mut tokio::sync::mpsc::UnboundedReceiver<StreamStatus>| {
        let mut seen = Vec::new();
        while let Ok(status) = statuses.try_recv() {
            seen.push(status);
        }
        seen
    };
    for seen in [collect(&mut sender_statuses), collect(&mut viewer_statuses)] {
        assert_eq!(seen[0], StreamStatus::Connecting);
        assert!(seen.contains(&StreamStatus::Ready), "{seen:?}");
    }
}

#[tokio::test]
async fn capture_failure_ends_the_stream_with_its_reason() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (frames_tx, frames) = tokio::sync::mpsc::channel(3);
    let failure = Arc::new(OnceLock::new());
    let video = Video {
        settings: Settings {
            source: SourceId::Window(1),
            width: 320,
            height: 240,
            fps: 30,
            cursor: false,
            audio: false,
        },
        frames,
        ready: Arc::new(AtomicBool::new(false)),
        keyframe: Arc::new(AtomicBool::new(true)),
        bitrate: Arc::new(AtomicU32::new(4_000_000)),
        audio: None,
        audio_epoch: Arc::new(AtomicU64::new(0)),
        failure: failure.clone(),
        stats: Arc::default(),
    };
    let sender = tokio::spawn(run_stream(
        credentials(1),
        Identity::generate(),
        Some(video),
        None,
        None,
        |_| {},
        url,
        true,
        None,
    ));
    let (tcp, _) = listener.accept().await.unwrap();
    let _ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    failure
        .set("The selected screen or window stopped sharing")
        .unwrap();
    drop(frames_tx);
    assert_eq!(
        timeout(Duration::from_secs(5), sender)
            .await
            .unwrap()
            .unwrap(),
        Err("The selected screen or window stopped sharing")
    );
}

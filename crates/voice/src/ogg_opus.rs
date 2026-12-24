//! Ogg Opus files, decoded a packet at a time as they play: Discord's voice
//! messages and many of its soundboard sounds are Ogg Opus, and rodio's
//! decoders have no Opus. Ogg pages are parsed here (no checksum check: the
//! file comes over TLS from Discord's CDN) and the packets go through the same
//! libopus the calls use. Only the compressed packets are kept, so a voice
//! message of several minutes isn't held in memory as samples.

use opus2::{Channels, Decoder};
use std::time::Duration;

/// The rate RustCord decodes Opus at.
pub const OPUS_RATE: u32 = 48_000;

/// Most samples per channel one Opus packet holds (120 ms).
const MAX_PACKET_SAMPLES: usize = 5_760;

/// How far before a seek target decoding starts (80 ms, as RFC 7845 §4.6
/// recommends), so the decoder has settled by the time the target is heard.
const PRE_ROLL: u64 = 3_840;

/// An Ogg Opus file being played (one or two channels, at [`OPUS_RATE`]).
pub struct OggOpus {
    /// The audio packets (everything after the two headers), one after another.
    data: Vec<u8>,
    /// Where each packet ends in `data`.
    ends: Vec<usize>,
    /// The sample (per channel, from the start of the stream) each packet starts at.
    starts: Vec<u64>,
    /// The encoder's warm-up at the start of the stream: decoded, never played.
    pre_skip: u64,
    /// Where the sound ends (the last page's granule position): the rest of the
    /// last packet is padding.
    end: u64,
    channels: u16,
    decoder: Decoder,
    /// The next packet to decode.
    next: usize,
    /// Samples before this one are decoded but not played: the pre-skip, or the
    /// pre-roll before a seek target.
    play_from: u64,
}

impl OggOpus {
    /// None if `bytes` aren't an Ogg Opus file RustCord can play.
    pub fn new(bytes: &[u8]) -> Option<Self> {
        // The identification header is alone on the first page. Looking for it first
        // spares reading through a file that is something else (Ogg Vorbis, MP3…).
        let segments = *bytes.get(26)? as usize;
        if !bytes.starts_with(b"OggS") || !bytes.get(27 + segments..35 + segments).is_some_and(|h| h == b"OpusHead") {
            return None;
        }
        let Packets { mut data, ends, granule } = ogg_packets(bytes)?;
        // The two headers and at least one packet of sound.
        if ends.len() < 3 {
            return None;
        }
        let head = &data[..ends[0]];
        if head.len() < 19 || !head.starts_with(b"OpusHead") || !data[ends[0]..ends[1]].starts_with(b"OpusTags") {
            return None;
        }
        let channels = head[9];
        let pre_skip = u16::from_le_bytes([head[10], head[11]]) as u64;
        let gain = i16::from_le_bytes([head[16], head[17]]);
        let layout = match channels {
            1 => Channels::Mono,
            2 => Channels::Stereo,
            _ => return None,
        };
        let mut decoder = Decoder::new(OPUS_RATE, layout).ok()?;
        // The header's output gain (Q7.8 dB), applied by libopus; it survives a reset.
        decoder.set_gain(gain.into()).ok()?;

        let audio = ends[1];
        data.drain(..audio);
        let ends: Vec<usize> = ends[2..].iter().map(|e| e - audio).collect();
        let mut starts = Vec::with_capacity(ends.len());
        let mut total = 0u64;
        let mut from = 0;
        for &to in &ends {
            starts.push(total);
            total += opus2::packet::get_nb_samples(&data[from..to], OPUS_RATE).unwrap_or(0) as u64;
            from = to;
        }
        let end = granule.filter(|g| (pre_skip..=total).contains(g)).unwrap_or(total);
        Some(Self { data, ends, starts, pre_skip, end, channels: channels.into(), decoder, next: 0, play_from: pre_skip })
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// How long the sound is.
    pub fn duration(&self) -> Duration {
        Duration::from_micros(self.end.saturating_sub(self.pre_skip) * 1_000 / 48)
    }

    /// Decode the next stretch of sound into `out` (interleaved samples, replacing
    /// what was there). False once the sound has ended.
    pub fn decode_next(&mut self, out: &mut Vec<f32>) -> bool {
        let n = self.channels as usize;
        while let (Some(&start), Some(&to)) = (self.starts.get(self.next), self.ends.get(self.next)) {
            if start >= self.end {
                break;
            }
            let from = if self.next == 0 { 0 } else { self.ends[self.next - 1] };
            self.next += 1;
            let packet = &self.data[from..to];
            if packet.is_empty() {
                continue;
            }
            out.clear();
            out.resize(MAX_PACKET_SAMPLES * n, 0.0);
            // A damaged packet is skipped rather than ending the sound.
            let Ok(frames) = self.decoder.decode_float(packet, out, false) else { continue };
            let keep_from = (self.play_from.saturating_sub(start) as usize).min(frames);
            let keep_to = (self.end.saturating_sub(start) as usize).min(frames);
            if keep_from < keep_to {
                out.truncate(keep_to * n);
                out.drain(..keep_from * n);
                return true;
            }
        }
        out.clear();
        false
    }

    /// Continue from `pos` into the sound (past the end: nothing is left to play).
    pub fn seek(&mut self, pos: Duration) {
        let target = (self.pre_skip + pos.as_micros() as u64 * 48 / 1_000).min(self.end);
        // Decoding starts a little before the target, at the packet holding that
        // point, from a fresh decoder state.
        let from = target.saturating_sub(PRE_ROLL);
        self.next = self.starts.partition_point(|&s| s <= from).saturating_sub(1);
        self.play_from = target;
        let _ = self.decoder.reset_state();
    }
}

/// The packets of the first logical stream in an Ogg file, one after another.
struct Packets {
    data: Vec<u8>,
    /// Where each packet ends in `data`.
    ends: Vec<usize>,
    /// The granule position of the stream's last page that has one.
    granule: Option<u64>,
}

fn ogg_packets(bytes: &[u8]) -> Option<Packets> {
    let mut p = Packets { data: Vec::with_capacity(bytes.len()), ends: Vec::new(), granule: None };
    let mut pos = 0usize;
    let mut serial: Option<u32> = None;
    while pos + 27 <= bytes.len() && &bytes[pos..pos + 4] == b"OggS" {
        let granule = u64::from_le_bytes(bytes[pos + 6..pos + 14].try_into().ok()?);
        let page_serial = u32::from_le_bytes(bytes[pos + 14..pos + 18].try_into().ok()?);
        let segments = bytes[pos + 26] as usize;
        let table = pos + 27;
        let mut data = table + segments;
        if data > bytes.len() {
            break;
        }
        let ours = *serial.get_or_insert(page_serial) == page_serial;
        // All ones: no packet ends on this page.
        if ours && granule != u64::MAX {
            p.granule = Some(granule);
        }
        for i in 0..segments {
            let len = bytes[table + i] as usize;
            let end = (data + len).min(bytes.len());
            if ours {
                p.data.extend_from_slice(&bytes[data..end]);
                if len < 255 {
                    p.ends.push(p.data.len());
                }
            }
            data = end;
        }
        pos = data;
    }
    (!p.ends.is_empty()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One Ogg page holding `packets` (each under 255 bytes).
    fn page(serial: u32, seq: u32, granule: u64, packets: &[&[u8]]) -> Vec<u8> {
        let mut p = b"OggS".to_vec();
        p.push(0);
        p.push(if seq == 0 { 2 } else { 0 });
        p.extend_from_slice(&granule.to_le_bytes());
        p.extend_from_slice(&serial.to_le_bytes());
        p.extend_from_slice(&seq.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p.push(packets.len() as u8);
        for pk in packets {
            p.push(pk.len() as u8);
        }
        for pk in packets {
            p.extend_from_slice(pk);
        }
        p
    }

    /// `frames` 20 ms frames of a 440 Hz tone, encoded with the same libopus, with
    /// a pre-skip of 312 and `last_granule` on the last page.
    fn tone(frames: usize, last_granule: u64) -> Vec<u8> {
        let mut enc = opus2::Encoder::new(OPUS_RATE, Channels::Mono, opus2::Application::Audio).unwrap();
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 1]);
        head.extend_from_slice(&312u16.to_le_bytes());
        head.extend_from_slice(&OPUS_RATE.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes());
        head.push(0);
        let mut file = page(7, 0, 0, &[&head]);
        file.extend(page(7, 1, 0, &[b"OpusTags\0\0\0\0\0\0\0\0"]));
        for f in 0..frames {
            let pcm: Vec<f32> = (0..960).map(|i| ((f * 960 + i) as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect();
            let mut packet = vec![0u8; 250];
            let n = enc.encode_float(&pcm, &mut packet).unwrap();
            packet.truncate(n);
            let granule = if f + 1 == frames { last_granule } else { (f as u64 + 1) * 960 };
            file.extend(page(7, f as u32 + 2, granule, &[&packet]));
        }
        file
    }

    /// Every sample still to play.
    fn rest(s: &mut OggOpus) -> Vec<f32> {
        let (mut all, mut buf) = (Vec::new(), Vec::new());
        while s.decode_next(&mut buf) {
            all.extend_from_slice(&buf);
        }
        all
    }

    #[test]
    fn decodes_an_encoded_ogg_opus_stream() {
        let mut s = OggOpus::new(&tone(5, 5 * 960)).expect("decodes");
        assert_eq!(s.channels(), 1);
        assert_eq!(s.duration(), Duration::from_micros((5 * 960 - 312) * 1_000 / 48));
        let pcm = rest(&mut s);
        assert_eq!(pcm.len(), 5 * 960 - 312);
        assert!(pcm.iter().any(|x| x.abs() > 0.2), "the tone survives");
        assert!(rest(&mut s).is_empty(), "nothing after the end");
    }

    #[test]
    fn only_ogg_opus_is_taken() {
        assert!(OggOpus::new(b"ID3\x03 not ogg").is_none());
        assert!(OggOpus::new(&page(1, 0, 0, &[b"\x01vorbis\0\0\0\0\x01\x44\xac\0\0"])).is_none());
        // The OpusHead page (27 + 1 + 19 bytes) and the OpusTags page (27 + 1 + 16).
        let headers = &tone(2, 2 * 960)[..47 + 44];
        assert!(OggOpus::new(headers).is_none(), "headers but no sound");
        assert!(OggOpus::new(&headers[..40]).is_none(), "a cut-off header");
    }

    #[test]
    fn ends_at_the_last_granule_and_seeks() {
        // The last packet ends 600 samples early: the rest is the encoder's padding.
        let total = 10 * 960 - 600;
        let mut s = OggOpus::new(&tone(10, total)).expect("decodes");
        assert_eq!(s.duration(), Duration::from_micros((total - 312) * 1_000 / 48));
        assert_eq!(rest(&mut s).len() as u64, total - 312);

        s.seek(Duration::from_millis(100));
        assert_eq!(rest(&mut s).len() as u64, total - 312 - 4_800);

        s.seek(Duration::ZERO);
        assert_eq!(rest(&mut s).len() as u64, total - 312, "back to the start");

        s.seek(Duration::from_secs(60));
        assert!(rest(&mut s).is_empty(), "past the end");
    }
}

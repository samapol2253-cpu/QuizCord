//! FakeNitro, the Rencord plugin (`rencord::plugins::fake_nitro` holds its
//! settings and text rules), in the client:
//!
//! - Sending: server emoji you can't use in the channel go out as links to
//!   their pictures, PNG and GIF stickers as a link, APNG stickers as a GIF
//!   made here and uploaded (Lottie ones can't be faked). Without Embed
//!   Links in the channel, Vencord's "Hold on!" asks first.
//! - Drawing: such links (anyone's) are drawn as the emoji or sticker, and
//!   their previews and sticker GIFs are hidden.
//! - The emoji and sticker pickers offer everything (see `EmojiRules::fake`),
//!   and Go Live every quality (`golive::stream_premium`).

use super::button::{Alert, Button};
use crate::app::{EditState, RustCord};
use crate::features::EmojiAccess;
use crate::i18n::tr;
use crate::markdown::{Block, Inline};
use discord::model::{permissions, Id, Message, Sticker, StickerItem, Upload, UploadData};
use eframe::egui;
use rencord::plugins::fake_nitro::{self as fake, Options};
use std::sync::mpsc::{Receiver, TryRecvError};

/// Vencord's notices, after a fake emoji's name and in a fake sticker's popout.
pub const EMOJI_NOTICE: &str = "This is a FakeNitro emoji and renders like a real emoji only for you. Appears as a link to non-plugin users.";
pub const STICKER_NOTICE: &str = "This is a FakeNitro sticker and renders like a real sticker only for you. Appears as a link to non-plugin users.";

/// Frames an animated sticker may have (Discord's are a few dozen).
const MAX_FRAMES: usize = 600;

/// A message (or edit) with FakeNitro links, held while "Hold on!" asks
/// whether to send it to a channel where links don't preview.
pub enum Ask {
    Send {
        channel: Id,
        content: String,
        /// The message box's text, put back if it isn't sent (none for a sticker).
        typed: String,
        /// Emoji it counts as using, for Frequently Used.
        used: Option<Vec<String>>,
        /// The files to send instead of the message box's (a sticker's: none).
        uploads: Option<Vec<Upload>>,
    },
    Edit {
        edit: EditState,
        /// The edit as typed, back in the edit box if it isn't saved.
        typed: String,
    },
}

/// An animated sticker on its way out as a GIF.
pub struct StickerGif {
    channel: Id,
    sticker: Id,
    /// Its APNG, while it downloads.
    uri: String,
    size: u32,
    /// The GIF, while it's made.
    made: Option<Receiver<Result<Vec<u8>, String>>>,
}

/// What FakeNitro changes in one message's text, for `render_blocks`.
pub struct FakeText {
    pub emojis: bool,
    pub compound: bool,
    /// Stickers whose links leave the text (they're drawn as stickers).
    pub stickers: Vec<Id>,
    /// Emoji drawn from links (their tooltip says so), filled in by drawing.
    pub faked: Vec<Id>,
}

/// How FakeNitro shows one message.
pub struct FakeView {
    pub text: Option<FakeText>,
    /// Stickers drawn after the message's own.
    pub stickers: Vec<StickerItem>,
    /// Uploads that are stickers, not drawn as files.
    pub sticker_files: Vec<Id>,
}

impl RustCord {
    /// `id`'s server emoji, from any server you're in (with that server).
    fn server_emoji(&self, id: Id) -> Option<(Id, &discord::model::GuildEmoji)> {
        self.store.guilds.iter().find_map(|(g, gs)| gs.guild.emojis.iter().find(|e| e.id == Some(id)).map(|e| (*g, e)))
    }

    /// `id`'s sticker, from any server you're in (Discord's own packs aren't kept).
    fn server_sticker(&self, id: Id) -> Option<(Id, &Sticker)> {
        self.store.guilds.iter().find_map(|(g, gs)| gs.guild.stickers.iter().find(|s| s.id == id).map(|s| (*g, s)))
    }

    /// You have `bit` in `channel` (always in DMs; when unknown, yes).
    fn may_in(&self, channel: Id, bit: u64) -> bool {
        match self.store.channels.get(&channel).filter(|c| c.guild_id.is_some()) {
            Some(c) => self.store.channel_perms(c).is_none_or(|p| p & bit != 0),
            None => true,
        }
    }

    /// The message with the server emoji you can't use in `channel` as
    /// links (FakeNitro's emoji bypass, Vencord's `canUseEmote`): another
    /// server's without Nitro (or without Use External Emojis), animated
    /// ones without Nitro, unavailable ones. None when there are none, or
    /// the bypass is off.
    pub fn fake_nitro_emojis(&self, content: &str, channel: Id) -> Option<String> {
        let o = self.fake_nitro().filter(|o| o.emoji_bypass)?;
        let rules = self.emoji_rules(Some(channel));
        o.fake_emojis(content, |id| {
            let (guild, e) = self.server_emoji(id)?;
            let usable = e.available != Some(false) && rules.access(guild, e.animated, e.managed) == EmojiAccess::Usable;
            (!usable).then(|| (e.name.clone().unwrap_or_else(|| "emoji".into()), e.animated))
        })
    }

    /// "Hold on!" asks before FakeNitro links go where they won't preview
    /// (no Embed Links), unless its setting turned that off.
    pub fn fake_nitro_asks(&self, channel: Id) -> bool {
        self.fake_nitro().is_some_and(|o| !o.skip_embed_check) && !self.may_in(channel, permissions::EMBED_LINKS)
    }

    /// FakeNitro's sticker bypass for a sticker picked in `channel`
    /// (Vencord's rules): None when it can be sent as it is (or the bypass
    /// is off), else whether it went out faked (false: refused, with a toast).
    pub fn fake_nitro_sticker(&mut self, channel: Id, id: Id) -> Option<bool> {
        let o = self.fake_nitro().filter(|o| o.sticker_bypass)?;
        // (Not one of your servers': one of Discord's own, free to everyone.)
        let (guild, s) = self.server_sticker(id).map(|(g, s)| (g, s.clone()))?;
        let here = self.store.channels.get(&channel).and_then(|c| c.guild_id);
        // Discord's canUseCustomStickersEverywhere: Nitro (not Basic).
        let nitro = self.store.me.as_ref().and_then(|u| u.premium_type) == Some(2);
        let everywhere = nitro && self.may_in(channel, permissions::USE_EXTERNAL_STICKERS);
        if s.available != Some(false) && (everywhere || Some(guild) == here) {
            return None;
        }
        if s.format_type == 2 {
            if !self.may_in(channel, permissions::ATTACH_FILES) {
                self.toast(tr("You cannot send this message because it contains an animated FakeNitro sticker, and you do not have permissions to attach files in the current channel."), true);
                return Some(false);
            }
            let size = o.sticker_size.clamp(16, 1024);
            let uri = Sticker::animated_url(id, 2, size).unwrap_or_default();
            self.fake_nitro_gif = Some(StickerGif { channel, sticker: id, uri, size, made: None });
            self.ctx.request_repaint();
            return Some(true);
        }
        let Some(content) = o.sticker_message(id, &s.name, s.format_type) else {
            self.toast(tr("Lottie stickers can't be sent as FakeNitro links."), true);
            return Some(false);
        };
        if self.fake_nitro_asks(channel) {
            self.fake_nitro_ask = Some(Ask::Send { channel, content, typed: String::new(), used: None, uploads: Some(Vec::new()) });
        } else {
            self.send_prepared(channel, content, Some(Vec::new()), None);
        }
        Some(true)
    }

    /// How FakeNitro draws `m` (Vencord's `transformAst`,
    /// `patchFakeNitroStickers` and `filterAttachments`); None when it
    /// changes nothing.
    pub fn fake_nitro_view(&self, m: &Message) -> Option<FakeView> {
        let gif = |a: &discord::model::Attachment| a.content_type.as_deref() == Some("image/gif");
        // (Most messages have no Discord CDN link and no GIF.)
        if !m.content.contains("discordapp.") && !m.attachments.iter().any(gif) {
            return None;
        }
        let o = self.fake_nitro().filter(Options::transforms)?;
        let known = |id: Id| self.server_sticker(id).map(|(_, s)| s);
        let mut view = FakeView { text: None, stickers: Vec::new(), sticker_files: Vec::new() };
        let mut leaving = Vec::new();
        if o.transform_stickers {
            for word in o.sticker_words(&m.content) {
                let url = fake::word_url(word);
                let item = if let Some((id, name)) = fake::fake_sticker(url) {
                    let s = known(id);
                    let format = s.map_or(if url.contains(".gif") { 4 } else { 1 }, |s| s.format_type);
                    let name = s.map(|s| s.name.clone()).or(name).unwrap_or_else(|| "FakeNitroSticker".into());
                    StickerItem { id, name, format_type: format }
                } else if let Some(s) = fake::gif_sticker_id(url).and_then(known) {
                    StickerItem { id: s.id, name: s.name.clone(), format_type: s.format_type }
                } else {
                    continue;
                };
                leaving.push(item.id);
                view.stickers.push(item);
            }
            for a in m.attachments.iter().filter(|a| gif(a)) {
                if let Some(s) = fake::gif_sticker_id(&a.url).and_then(known) {
                    view.stickers.push(StickerItem { id: s.id, name: s.name.clone(), format_type: s.format_type });
                    view.sticker_files.push(a.id);
                }
            }
        }
        // (Only then: a lone link to another picture keeps Discord's look,
        // the picture without its link.)
        let emojis = o.transform_emojis && fake::links_emoji(&m.content);
        if emojis || !leaving.is_empty() {
            view.text = Some(FakeText { emojis, compound: o.compound, stickers: leaving, faked: Vec::new() });
        }
        (view.text.is_some() || !view.stickers.is_empty()).then_some(view)
    }

    /// Whether `e` only previews a fake emoji or sticker of `m` (Vencord's
    /// `shouldIgnoreEmbed`).
    pub fn fake_nitro_hides_embed(&self, o: &Options, m: &Message, e: &discord::model::Embed) -> bool {
        if e.kind.as_deref() != Some("image") {
            return false;
        }
        let Some(url) = e.url.as_deref().or(e.image.as_ref().map(|i| i.url.as_str())) else { return false };
        o.hides_embed(&m.content, url, |id| self.server_sticker(id).is_some())
    }

    /// The parsed message with FakeNitro's links drawn as emoji (and
    /// sticker links taken out); the emoji names come from your servers,
    /// else the link.
    pub fn fake_nitro_blocks(&self, blocks: Vec<Block>, f: &mut FakeText) -> Vec<Block> {
        let (blocks, faked) = transform_blocks(blocks, f, |id| self.server_emoji(id).and_then(|(_, e)| e.name.clone()));
        f.faked = faked;
        blocks
    }

    /// "Hold on!" while it asks, and an animated sticker's GIF while it's made.
    pub fn fake_nitro_ui(&mut self, ctx: &egui::Context) {
        self.fake_nitro_gif_step(ctx);
        if self.fake_nitro_ask.is_none() {
            return;
        }
        let t = self.theme.clone();
        let before = self.fake_nitro().is_some_and(|o| o.skip_embed_check);
        let mut dont_ask = before;
        let title = tr("Hold on!");
        let subtitle = tr("You are trying to send/edit a message that contains a FakeNitro emoji or sticker, however you do not have permissions to embed links in the current channel. Are you sure you want to send this message? Your FakeNitro items will appear as a link only.");
        let answer = Alert::new("fake_nitro_embeds", title, Button::primary("Send Anyway")).subtitle(subtitle).show(ctx, &t, |ui| {
            super::compose_tools::checkbox(ui, &t, &mut dont_ask, "Don't ask again");
        });
        if dont_ask != before {
            if let Some(i) = self.rencord.entries().iter().position(|e| e.meta.id == fake::ID) {
                self.rencord.set_setting(i, "disableEmbedPermissionCheck", rencord::SettingValue::Bool(dont_ask));
            }
        }
        if answer.confirm {
            match self.fake_nitro_ask.take() {
                Some(Ask::Send { channel, content, used, uploads, .. }) => self.send_prepared(channel, content, uploads, used),
                Some(Ask::Edit { edit, .. }) => self.submit_edit(edit),
                None => {}
            }
        } else if answer.cancel {
            match self.fake_nitro_ask.take() {
                // As in Discord: what wasn't sent stays in the box.
                Some(Ask::Send { channel, typed, .. }) if !typed.is_empty() => {
                    let draft = self.drafts.entry(channel).or_default();
                    if draft.trim().is_empty() {
                        *draft = typed;
                    }
                }
                Some(Ask::Edit { edit, typed }) => self.editing = Some(EditState { text: typed, focus: true, ..edit }),
                _ => {}
            }
        }
    }

    /// Moves an animated sticker along: its APNG downloads, becomes a GIF
    /// off the UI thread, and goes out as `<sticker id>.gif`.
    fn fake_nitro_gif_step(&mut self, ctx: &egui::Context) {
        let Some(job) = self.fake_nitro_gif.as_mut() else { return };
        if let Some(made) = &job.made {
            let result = match made.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("the converter stopped".to_string()),
                Ok(result) => result,
            };
            let Some(job) = self.fake_nitro_gif.take() else { return };
            match result {
                Ok(gif) => {
                    let file = Upload { filename: format!("{}.gif", job.sticker), description: None, data: UploadData::Memory(gif.into()) };
                    self.send_prepared(job.channel, String::new(), Some(vec![file]), None);
                }
                Err(e) => {
                    log::warn!("sticker gif: {e}");
                    self.toast(tr("Couldn't convert that sticker."), true);
                }
            }
            return;
        }
        let bytes = match ctx.try_load_bytes(&job.uri) {
            Ok(egui::load::BytesPoll::Ready { bytes, .. }) => bytes.to_vec(),
            Ok(egui::load::BytesPoll::Pending { .. }) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(e) => {
                log::debug!("sticker gif: {}: {e}", crate::net_images::log_url(&job.uri));
                self.fake_nitro_gif = None;
                self.toast(tr("Couldn't convert that sticker."), true);
                return;
            }
        };
        // (Done with the download: the GIF is made from this copy.)
        ctx.forget_image(&job.uri);
        let (tx, rx) = std::sync::mpsc::channel();
        let (size, ctx) = (job.size, ctx.clone());
        job.made = Some(rx);
        let spawned = std::thread::Builder::new().name("rustcord-sticker-gif".into()).spawn(move || {
            let _ = tx.send(crate::net_images::survive_panic("sticker gif", || apng_to_gif(&bytes, size)));
            ctx.request_repaint();
        });
        if spawned.is_err() {
            self.fake_nitro_gif = None;
            self.toast(tr("Couldn't convert that sticker."), true);
        }
    }
}

/// [`RustCord::fake_nitro_blocks`]: the blocks, and the emoji drawn from links.
/// Without compound sentences only a message that is one link changes.
/// Spoilered links stay links, as in Vencord (they're inside a spoiler there).
fn transform_blocks(blocks: Vec<Block>, f: &FakeText, name_of: impl Fn(Id) -> Option<String>) -> (Vec<Block>, Vec<Id>) {
    let one_link = matches!(blocks.as_slice(), [Block::Line { inlines, .. }] if inlines.len() == 1);
    let mut faked = Vec::new();
    if !f.compound && !one_link {
        return (blocks, faked);
    }
    let blocks = blocks
        .into_iter()
        .filter_map(|b| {
            let Block::Line { kind, inlines } = b else { return Some(b) };
            let was_empty = inlines.is_empty();
            let inlines: Vec<Inline> = inlines
                .into_iter()
                .filter_map(|i| {
                    let Inline::Link { url, style, .. } = &i else { return Some(i) };
                    if style.spoiler.is_some() {
                        return Some(i);
                    }
                    if let Some(id) = fake::fake_sticker(url).map(|(id, _)| id).or_else(|| fake::gif_sticker_id(url)) {
                        if f.stickers.contains(&id) {
                            return None;
                        }
                    }
                    match fake::fake_emoji(url).filter(|_| f.emojis) {
                        Some(e) => {
                            faked.push(e.id);
                            let name = name_of(e.id).or(e.name).unwrap_or_else(|| "FakeNitroEmoji".into());
                            Some(Inline::Emoji { name, id: e.id, animated: e.animated })
                        }
                        None => Some(i),
                    }
                })
                .collect();
            // (A line that held only stickers goes; a blank line stays.)
            (was_empty || !inlines.is_empty()).then_some(Block::Line { kind, inlines })
        })
        .collect();
    (blocks, faked)
}

/// An animated sticker (APNG) as a looping GIF `size` px square, the
/// sticker scaled into its top-left like Vencord's canvas.
pub fn apng_to_gif(bytes: &[u8], size: u32) -> Result<Vec<u8>, String> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::codecs::png::PngDecoder;
    use image::{imageops, AnimationDecoder, Frame, ImageDecoder, RgbaImage};
    let mut decoder = PngDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if !decoder.is_apng().map_err(|e| e.to_string())? {
        return Err("not an animated PNG".into());
    }
    decoder.set_limits(crate::net_images::picture_limits()).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    {
        let mut gif = GifEncoder::new_with_speed(&mut out, 10);
        gif.set_repeat(Repeat::Infinite).map_err(|e| e.to_string())?;
        for frame in decoder.apng().map_err(|e| e.to_string())?.into_frames().take(MAX_FRAMES) {
            let frame = frame.map_err(|e| e.to_string())?;
            let delay = frame.delay();
            let picture = frame.into_buffer();
            let (w, h) = picture.dimensions();
            let scale = size as f32 / w.max(h).max(1) as f32;
            let (sw, sh) = (((w as f32 * scale).round() as u32).clamp(1, size), ((h as f32 * scale).round() as u32).clamp(1, size));
            let mut canvas = RgbaImage::new(size, size);
            imageops::overlay(&mut canvas, &imageops::resize(&picture, sw, sh, imageops::FilterType::Triangle), 0, 0);
            gif.encode_frame(Frame::from_parts(canvas, 0, 0, delay)).map_err(|e| e.to_string())?;
        }
    }
    if out.len() < 16 {
        return Err("no frames".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    fn text(stickers: Vec<Id>, compound: bool) -> FakeText {
        FakeText { emojis: true, compound, stickers, faked: Vec::new() }
    }

    #[test]
    fn a_fake_emoji_link_is_drawn_as_the_emoji() {
        let link = "[kekw](https://cdn.discordapp.com/emojis/2.png?size=48&name=kekw&lossless=true)";
        let (blocks, faked) = transform_blocks(parse(link), &text(Vec::new(), false), |_| None);
        assert_eq!(faked, vec![Id(2)]);
        assert!(matches!(&blocks[..], [Block::Line { inlines, .. }] if matches!(&inlines[..], [Inline::Emoji { name, id: Id(2), animated: false }] if name == "kekw")));
        // A server you're in names it; nothing names it: Vencord's fallback.
        let (blocks, _) = transform_blocks(parse("https://cdn.discordapp.com/emojis/2.gif"), &text(Vec::new(), false), |_| Some("real".into()));
        assert!(matches!(&blocks[..], [Block::Line { inlines, .. }] if matches!(&inlines[..], [Inline::Emoji { name, animated: true, .. }] if name == "real")));
        let (blocks, _) = transform_blocks(parse("https://cdn.discordapp.com/emojis/2.png"), &text(Vec::new(), false), |_| None);
        assert!(matches!(&blocks[..], [Block::Line { inlines, .. }] if matches!(&inlines[..], [Inline::Emoji { name, .. }] if name == "FakeNitroEmoji")));
    }

    #[test]
    fn sentences_change_only_with_compound_sentences_on() {
        let msg = "look https://cdn.discordapp.com/emojis/2.png and https://media.discordapp.net/stickers/9.png?size=160";
        let (blocks, faked) = transform_blocks(parse(msg), &text(vec![Id(9)], false), |_| None);
        assert!(faked.is_empty());
        assert_eq!(blocks, parse(msg));
        let (blocks, faked) = transform_blocks(parse(msg), &text(vec![Id(9)], true), |_| None);
        assert_eq!(faked, vec![Id(2)]);
        let Block::Line { inlines, .. } = &blocks[0] else { panic!("a line") };
        assert!(inlines.iter().any(|i| matches!(i, Inline::Emoji { id: Id(2), .. })));
        assert!(!inlines.iter().any(|i| matches!(i, Inline::Link { .. })), "the sticker's link is gone");
        // Spoilered: left alone.
        let (_, faked) = transform_blocks(parse("||https://cdn.discordapp.com/emojis/2.png||"), &text(Vec::new(), true), |_| None);
        assert!(faked.is_empty());
    }

    #[test]
    fn a_sticker_link_leaves_the_text() {
        let (blocks, _) = transform_blocks(parse("https://media.discordapp.net/stickers/9.png?size=160"), &text(vec![Id(9)], false), |_| None);
        assert!(blocks.is_empty());
        // Not drawn as a sticker (not in the list): the link stays.
        let (blocks, _) = transform_blocks(parse("https://media.discordapp.net/stickers/9.png?size=160"), &text(Vec::new(), false), |_| None);
        assert_eq!(blocks.len(), 1);
    }

    /// A 4x4 APNG: a red frame, then a clear one (100 ms each).
    const TWO_FRAMES: [u8; 210] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4,
        0, 0, 0, 4, 8, 6, 0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 8, 97, 99, 84,
        76, 0, 0, 0, 2, 0, 0, 0, 0, 243, 141, 147, 112, 0, 0, 0, 26, 102, 99, 84,
        76, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 1, 0, 10, 0, 0, 87, 114, 3, 225, 0, 0, 0, 21, 73, 68, 65, 84, 120,
        218, 99, 252, 207, 192, 240, 159, 1, 9, 48, 49, 160, 1, 194, 2, 0, 131, 209, 2, 6,
        179, 75, 210, 155, 0, 0, 0, 26, 102, 99, 84, 76, 0, 0, 0, 1, 0, 0, 0, 4,
        0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 10, 0, 0, 204, 1,
        233, 53, 0, 0, 0, 24, 102, 100, 65, 84, 0, 0, 0, 2, 120, 218, 99, 100, 96, 248,
        207, 128, 12, 152, 24, 208, 0, 97, 1, 0, 66, 19, 1, 7, 26, 108, 67, 190, 0, 0,
        0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn an_animated_png_becomes_a_looping_gif() {
        use image::{codecs::gif::GifDecoder, AnimationDecoder};
        let gif = apng_to_gif(&TWO_FRAMES, 32).expect("a gif");
        let frames = GifDecoder::new(std::io::Cursor::new(&gif)).expect("gif").into_frames().collect_frames().expect("frames");
        assert_eq!(frames.len(), 2);
        let first = frames[0].buffer();
        assert_eq!(first.dimensions(), (32, 32));
        let px = first.get_pixel(16, 16);
        assert!(px[0] > 200 && px[2] < 50 && px[3] == 255, "red: {px:?}");
        assert_eq!(frames[1].buffer().get_pixel(16, 16)[3], 0, "clear");
        assert_eq!(frames[0].delay().numer_denom_ms(), (100, 1));
        // A still PNG isn't animated, and junk isn't a picture: refused.
        let mut png = Vec::new();
        image::RgbaImage::new(2, 2).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("png");
        assert!(apng_to_gif(&png, 32).is_err());
        assert!(apng_to_gif(b"not a png", 32).is_err());
    }
}

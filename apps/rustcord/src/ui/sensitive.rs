//! Discord's sensitive content filters on screen: the cover over flagged
//! pictures and videos (a grey box, the warning, the eye that shows it),
//! the scans RustCord asks Discord for, and the settings block in
//! Messaging Permissions. Which media is covered is worked out in
//! `crate::sensitive`; sizes, colours and strings are Discord web's.

use super::chat::{spoiler_colors, UiAction};
use crate::app::RustCord;
use crate::sensitive::{self as filters, Place, Scan, ScanRequest, BLOCK, BLUR, EXPLICIT, GORE, SHOW};
use crate::style::{icon, icon_font, medium, overlay, Theme};
use discord::model::{Attachment, Embed, Id, Message, UnfurledMedia};
use discord::settings_proto::Leaf;
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align, Align2, Color32, CursorIcon, FontId, Rect, Response, Rounding, Sense, Stroke, TextFormat, Ui, Vec2};
use std::time::{Duration, Instant};

const WARNING_ICON: &[u8] = include_bytes!("../../assets/sensitive/image-warning.svg");
const IMAGE_ICON: &[u8] = include_bytes!("../../assets/sensitive/image.svg");

/// `revealed` keys for covered media: an attachment's is (its id, this); an
/// embed's (the message's, this + 1 + its index); a component picture's
/// (the message's, this + [`COMPONENT`] + a hash of its URL).
pub(crate) const KEY: usize = 1 << 30;
const COMPONENT: usize = 1 << 20;
/// What a locked eye sends (with `Id(0)`): nothing is shown, a toast says why.
pub(crate) const LOCKED: usize = KEY - 1;

/// Discord's smallest cover for a single picture (room for its words).
const MIN_SINGLE: Vec2 = vec2(146.0, 212.0);

/// The support article Discord's settings link to.
const LEARN_MORE: &str = "18210995019671";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Eye {
    /// Verified teens get none: covered media stays covered.
    None,
    /// Showing needs the adult age group (see `Age::show_locked`).
    Locked,
    Toggle,
}

/// How one piece of media is drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cover {
    pub scan: Scan,
    key: (Id, usize),
    /// Flagged, and shown with the eye.
    pub shown: bool,
    eye: Eye,
    /// Which cell of a gallery (whose cells share one embed's cover).
    cell: usize,
    /// A video with its controls along the bottom: the eye sits above them.
    video: bool,
}

impl Cover {
    pub const CLEAR: Cover = Cover { scan: Scan::Clear, key: (Id(0), 0), shown: false, eye: Eye::None, cell: 0, video: false };

    /// The cover of a gallery's `cell` (for its own widget ids).
    pub fn in_cell(self, cell: usize) -> Cover {
        Cover { cell, ..self }
    }

    /// The cover of a video that plays here (with controls).
    pub fn on_video(self, video: bool) -> Cover {
        Cover { video, ..self }
    }

    /// Is the media under the cover (not drawn, nor downloaded)?
    pub fn hides(&self) -> bool {
        match self.scan {
            Scan::Clear => false,
            Scan::Pending => true,
            Scan::Flagged => !self.shown,
        }
    }
}

impl RustCord {
    /// The harms covered in `m`'s place (none in your own messages).
    pub(crate) fn sensitive_mask(&self, m: &Message) -> u8 {
        if self.store.me_id() == Some(m.author.id) {
            return 0;
        }
        let masks = self.sensitive_masks.get().unwrap_or_else(|| {
            let v = filters::masks(|p| self.account_proto.uint(p), &self.store.age);
            self.sensitive_masks.set(Some(v));
            v
        });
        let place = if !self.store.is_dm_channel(m.channel_id) {
            Place::Server
        } else if self.store.relationships.get(&m.author.id).is_some_and(|r| r.kind == 1) {
            Place::FriendDm
        } else {
            Place::OtherDm
        };
        masks[place as usize]
    }

    fn cover(&self, scan: Scan, key: (Id, usize)) -> Cover {
        let age = &self.store.age;
        let eye = if age.verified_teen() {
            Eye::None
        } else if age.show_locked() {
            Eye::Locked
        } else {
            Eye::Toggle
        };
        Cover { scan, key, shown: scan == Scan::Flagged && eye == Eye::Toggle && self.revealed.contains(&key), eye, cell: 0, video: false }
    }

    pub(super) fn attachment_cover(&self, a: &Attachment, mask: u8) -> Cover {
        if mask == 0 {
            return Cover::CLEAR;
        }
        self.cover(filters::attachment(a, mask, self.store.age.scan_version), (a.id, KEY))
    }

    pub(super) fn embed_cover(&self, m: &Message, idx: usize, e: &Embed, mask: u8) -> Cover {
        if mask == 0 {
            return Cover::CLEAR;
        }
        // Keyed by its place and its media: an edit that swaps the picture
        // covers it again.
        let media = e.video.as_ref().or(e.image.as_ref()).or(e.thumbnail.as_ref()).map(|v| v.url.as_str());
        self.cover(filters::embed(e, m.author.bot, mask, self.store.age.scan_version), (m.id, KEY + 1 + slot((idx, media), COMPONENT - 1)))
    }

    pub(super) fn component_cover(&self, m: &Message, media: &UnfurledMedia, mask: u8) -> Cover {
        if mask == 0 {
            return Cover::CLEAR;
        }
        self.cover(filters::component(media, mask), (m.id, KEY + COMPONENT + slot(&media.url, COMPONENT)))
    }

    /// A spoiler, or covered media's eye, clicked: spoilers open for good,
    /// the eye shows and covers again.
    pub(crate) fn reveal(&mut self, id: Id, k: usize) {
        if k == LOCKED {
            self.toast(crate::i18n::tr("Confirm your age group on discord.com to see this."), false);
        } else if k >= KEY && !self.revealed.insert((id, k)) {
            self.revealed.remove(&(id, k));
            self.stop_covered_video(id);
        } else {
            self.revealed.insert((id, k));
        }
    }

    /// Covered again: a video of it (`id`: the attachment's, or the message's
    /// for embeds) stops playing.
    fn stop_covered_video(&mut self, id: Id) {
        let Some(url) = self.video_player.as_ref().map(|p| p.url.clone()) else { return };
        let is = |u: &str| u == url;
        let plays = |m: &Message| {
            m.attachments.iter().any(|a| (a.id == id || m.id == id) && (is(&a.url) || is(&a.proxy_url)))
                || m.id == id && m.embeds.iter().filter_map(|e| e.video.as_ref()).any(|v| is(&v.url) || v.proxy_url.as_deref().is_some_and(is))
        };
        let shown = [self.current_channel, self.thread_panel].into_iter().flatten().filter_map(|c| self.store.messages.get(&c)).any(|cm| cm.list.iter().any(plays));
        if shown {
            self.video_player = None;
        }
    }

    /// Discord's cover in `rect` (already laid out): the grey box; for
    /// flagged media the warning (`words`: with "May contain sensitive
    /// content", for a single picture) and the eye. Clicks on it go nowhere
    /// else.
    pub(super) fn paint_sensitive(&self, ui: &mut Ui, rect: Rect, rounding: Rounding, c: &Cover, words: bool, actions: &mut Vec<UiAction>) {
        ui.interact(rect, ui.id().with(("sensitive", c.key, c.cell)), Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        ui.painter().rect_filled(rect, rounding, spoiler_colors(&self.theme).0);
        if c.scan != Scan::Flagged {
            return;
        }
        let galley = words.then(|| {
            let mut job = LayoutJob::single_section(
                crate::i18n::tr("May contain sensitive content").to_string(),
                TextFormat { font_id: FontId::proportional(14.0), color: Color32::WHITE, line_height: Some(18.0), ..Default::default() },
            );
            job.wrap.max_width = (rect.width() - 24.0).max(16.0);
            job.halign = Align::Center;
            ui.fonts(|f| f.layout_job(job))
        });
        let height = 32.0 + galley.as_ref().map_or(0.0, |g| 4.0 + g.size().y);
        let top = (rect.center().y - height / 2.0).max(rect.top() + 8.0);
        let mark = Rect::from_min_size(pos2(rect.center().x - 16.0, top), vec2(32.0, 32.0));
        egui::Image::new(super::add_server::tinted_svg("sensitive-warning", WARNING_ICON, Color32::WHITE)).paint_at(ui, mark);
        if let Some(g) = galley {
            ui.painter().with_clip_rect(rect).galley(pos2(rect.center().x, mark.bottom() + 4.0), g, Color32::WHITE);
        }
        self.sensitive_eye(ui, rect, c, actions);
    }

    /// [`Self::paint_sensitive`] in a box `size` big laid out here.
    pub(super) fn covered_box(&self, ui: &mut Ui, size: Vec2, rounding: f32, c: &Cover, words: bool, actions: &mut Vec<UiAction>) -> Rect {
        let size = if words { size.max(MIN_SINGLE).min(vec2(ui.available_width().max(MIN_SINGLE.x), f32::INFINITY)) } else { size };
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        self.paint_sensitive(ui, rect, Rounding::same(rounding), c, words, actions);
        rect
    }

    /// The eye in the corner of flagged media (`rect`), covered or shown;
    /// on a shown video 36 px up, clear of its controls (as Discord's).
    pub(super) fn sensitive_eye(&self, ui: &mut Ui, rect: Rect, c: &Cover, actions: &mut Vec<UiAction>) {
        let bottom = if c.video && c.shown { 36.0 } else { 4.0 };
        if c.scan != Scan::Flagged || c.eye == Eye::None || rect.width() < 40.0 || rect.height() < 36.0 + bottom {
            return;
        }
        let r = Rect::from_min_size(rect.right_bottom() - vec2(36.0, 32.0 + bottom), vec2(32.0, 32.0));
        let resp = ui.interact(r, ui.id().with(("sensitive-eye", c.key, c.cell)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let p = ui.painter();
        p.rect(r, 8.0, Color32::from_black_alpha(if resp.hovered() { 163 } else { 143 }), Stroke::new(1.0_f32, crate::style::rgba(151, 151, 159, 10)));
        p.text(r.center(), Align2::CENTER_CENTER, if c.shown { icon::EYE } else { icon::EYE_SLASH }, icon_font(16.0), Color32::WHITE);
        if resp.clicked() {
            actions.push(match c.eye {
                Eye::Locked => UiAction::Reveal(Id(0), LOCKED),
                _ => UiAction::Reveal(c.key.0, c.key.1),
            });
        }
    }

    // ---- scans ---------------------------------------------------------------

    /// Every copy of a message RustCord holds: the channel's, a forum card's,
    /// pins, search results, the inbox, saved messages, a message request.
    fn copies(&self, channel: Id, id: Id) -> impl Iterator<Item = &Message> {
        let is = move |m: &&Message| m.id == id && m.channel_id == channel;
        let pins = match &self.pins {
            Some((_, _, Some(Ok(list)))) => list.as_slice(),
            _ => &[],
        };
        let search = match &self.search {
            Some((_, Some(Ok((_, list))))) => list.as_slice(),
            _ => &[],
        };
        self.store
            .message(channel, id)
            .into_iter()
            .chain(self.forum.first_message(channel).filter(is))
            .chain(pins.iter().filter(is))
            .chain(search.iter().filter(is))
            .chain(self.inbox.as_ref().and_then(|i| i.message(channel, id)))
            .chain(self.saved.message(channel, id))
            .chain(self.request_previews.get(&channel).filter(is))
    }

    /// `f` on each copy but the channel's and the saved one (those an edit
    /// already reaches).
    pub(crate) fn other_copies_mut(&mut self, channel: Id, id: Id, mut f: impl FnMut(&mut Message)) {
        let is = |m: &Message| m.id == id && m.channel_id == channel;
        if let Some(m) = self.forum.first_message_mut(channel).filter(|m| is(m)) {
            f(m);
        }
        if let Some((_, _, Some(Ok(list)))) = &mut self.pins {
            list.iter_mut().filter(|m| is(m)).for_each(&mut f);
        }
        if let Some((_, Some(Ok((_, list))))) = &mut self.search {
            list.iter_mut().filter(|m| is(m)).for_each(&mut f);
        }
        if let Some(m) = self.inbox.as_mut().and_then(|i| i.message_mut(channel, id)) {
            f(m);
        }
        if let Some(m) = self.request_previews.get_mut(&channel).filter(|m| is(m)) {
            f(m);
        }
    }

    /// No answer came: every copy shows its media.
    fn give_up_copies(&mut self, channel: Id, id: Id) {
        if let Some(m) = self.store.message_mut(channel, id) {
            filters::give_up(m);
        }
        if let Some(m) = self.saved.message_mut(channel, id) {
            filters::give_up(m);
        }
        self.other_copies_mut(channel, id, filters::give_up);
    }

    /// Some copy of the message still waits for a scan.
    fn scan_waits(&self, channel: Id, id: Id) -> bool {
        let valid = self.store.age.scan_version;
        self.copies(channel, id).any(|m| filters::message_pending(m, self.sensitive_mask(m), valid))
    }

    /// Where Discord web asks about what loads and arrives: the open channel
    /// and the thread open beside it.
    pub(crate) fn scans_here(&self, channel: Id) -> bool {
        self.current_channel == Some(channel) || self.thread_panel == Some(channel)
    }

    /// Ask Discord to scan the media of these messages that hasn't been (as
    /// Discord web does for what it shows). `delay`: a new message in a busy
    /// place waits a moment, so not every client asks at once; `batch`: in
    /// one request for several channels (forum posts, search results).
    pub(crate) fn ask_scans(&mut self, channel: Id, ids: &[Id], delay: Duration, batch: bool) {
        let now = Instant::now();
        for &id in ids {
            // (Asked about too often: its media just shows.)
            if self.scan_waits(channel, id) && !self.scans.ask(channel, id, delay, batch, now) {
                self.give_up_copies(channel, id);
            }
        }
        if !self.scans.is_empty() {
            self.ctx.request_repaint();
        }
    }

    /// Everything loaded in `channel`: on opening it (or a thread beside it),
    /// and after the filters changed.
    pub(crate) fn ask_loaded_scans(&mut self, channel: Id) {
        let ids: Vec<Id> = self.store.messages.get(&channel).map(|cm| cm.list.iter().map(|m| m.id).collect()).unwrap_or_default();
        self.ask_scans(channel, &ids, Duration::ZERO, false);
    }

    /// Pins or search results that came: one channel's are asked about
    /// there, several channels' in one batch (as Discord web does).
    pub(crate) fn ask_listed_scans(&mut self, list: &[(Id, Id)]) {
        let batch = list.iter().any(|&(c, _)| Some(c) != list.first().map(|f| f.0));
        for &(channel, id) in list {
            self.ask_scans(channel, &[id], Duration::ZERO, batch);
        }
    }

    /// A new message: asked about at once in DMs and threads, within 0.8 s
    /// in a server's channels (Discord web's spread; it also spreads threads
    /// of 50 people or more, a count RustCord doesn't keep).
    pub(crate) fn ask_scan_new(&mut self, channel: Id, id: Id) {
        let busy = self.store.channels.get(&channel).is_some_and(|c| c.guild_id.is_some() && !discord::model::channel_kind::is_thread(c.kind));
        let delay = if busy { Duration::from_millis(rand::random::<u64>() % 801) } else { Duration::ZERO };
        self.ask_scans(channel, &[id], delay, false);
    }

    /// An edit: its media may have been scanned meanwhile (the answer), or
    /// still waits (asked about again where you are).
    pub(crate) fn scan_updated(&mut self, channel: Id, id: Id) {
        if !self.scan_waits(channel, id) {
            self.scans.answered(id);
        } else if !self.scans.waiting_for(id) && self.scans_here(channel) {
            self.ask_scans(channel, &[id], Duration::ZERO, false);
        }
    }

    /// Send the scans due, and show what waited too long.
    pub(crate) fn scans_frame(&mut self, ctx: &egui::Context) {
        if self.scans.is_empty() {
            return;
        }
        let now = Instant::now();
        // (What was deleted or answered meanwhile isn't asked about.)
        let mut scans = std::mem::take(&mut self.scans);
        let due = scans.due(now, |c, m| self.scan_waits(c, m));
        self.scans = scans;
        for request in due {
            // (The demo has nobody to ask: its media just waits.)
            if self.demo {
                continue;
            }
            let (path, body) = request.path_and_body();
            let tag = match request {
                ScanRequest::Channel(c, _) => format!("{SCAN_TAG}{c}"),
                ScanRequest::Batch(_) => format!("{SCAN_TAG}batch"),
            };
            self.api(&tag, reqwest::Method::PATCH, path, Some(body));
        }
        let expired = self.scans.expired(now);
        for &(channel, id) in &expired {
            self.give_up_copies(channel, id);
        }
        if !expired.is_empty() {
            ctx.request_repaint();
        }
        if let Some(next) = self.scans.next() {
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }
    }

    // ---- settings ------------------------------------------------------------

    /// Settings → Messaging Permissions → Content Filters: Discord's two tabs
    /// (Mature Sexual Media, Graphic Media), each with its three places.
    pub(super) fn content_filters_ui(&mut self, ui: &mut Ui, t: &Theme) {
        let age = self.store.age;
        if age.show_locked() && age.nsfw_allowed {
            age_notice(ui, t);
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new(crate::i18n::tr("Sensitive content filters")).font(crate::style::bold_font(16.0)).color(t.header_primary));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let text = crate::i18n::tr("Choose how you want to see image-based media detected by Discord's sensitive content filters.");
            ui.label(egui::RichText::new(format!("{text} ")).size(14.0).color(t.text_normal));
            let link = ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr("Learn more")).size(14.0).color(t.text_link)).sense(Sense::click()));
            if link.hovered() {
                ui.painter().hline(link.rect.x_range(), link.rect.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
            }
            if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                let url = format!("https://support.discord.com/hc/{}/articles/{LEARN_MORE}", crate::i18n::locale().to_lowercase());
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        });
        ui.add_space(20.0);

        let tab_id = ui.id().with("sensitive-tab");
        let tab: usize = ui.data(|d| d.get_temp(tab_id)).unwrap_or(0);
        let harm = if tab == 1 { GORE } else { EXPLICIT };
        let full = ui.available_width();
        // Discord: a 164 px column of tabs, the rows 47 px after it; on a
        // narrow page the tabs go above the rows.
        let side = full >= 164.0 + 47.0 + 300.0;
        let top = ui.cursor().top();
        let left = ui.cursor().left();
        let tabs = [("Mature Sexual Media", EXPLICIT), ("Graphic Media", GORE)];
        let mut tab_rects = Vec::new();
        for (i, (name, _)) in tabs.iter().enumerate() {
            let r = if side {
                Rect::from_min_size(pos2(left, top + 13.0 + 56.0 * i as f32), vec2(164.0, 36.0))
            } else {
                Rect::from_min_size(pos2(left, top + 40.0 * i as f32), vec2(full, 36.0))
            };
            tab_rects.push((r, *name, i));
        }
        if !side {
            ui.add_space(40.0 * tabs.len() as f32 + 8.0);
        }
        for (r, name, i) in tab_rects {
            let resp = ui.interact(r, tab_id.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let selected = i == tab;
            let brand = t.brand_shade(Color32::from_rgb(121, 141, 249));
            let (bar, text) = if selected {
                (Rect::from_min_size(r.min, vec2(2.0, r.height())), brand)
            } else {
                (Rect::from_min_size(r.min, vec2(1.0, r.height())), if resp.hovered() { t.interactive_hover } else { t.interactive_normal })
            };
            ui.painter().rect_filled(bar, 0.0, if selected { brand } else { t.border_subtle });
            ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr(name), FontId::proportional(16.0), text);
            if resp.clicked() && !selected {
                ui.data_mut(|d| d.insert_temp(tab_id, i));
            }
        }

        let rows_left = if side { left + 164.0 + 47.0 } else { left };
        let rows_w = full - (rows_left - left);
        let rows = Rect::from_min_size(pos2(rows_left, if side { top } else { ui.cursor().top() }), vec2(rows_w, 0.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rows.with_max_y(rows.top() + 4000.0)).layout(egui::Layout::top_down(Align::Min)));
        let mut pick = None;
        let filter = self.account_proto.uint(&[6, 19]);
        let ready = self.demo || !self.account_proto.is_empty();
        let levels: Vec<u64> = Place::ALL.iter().map(|&p| filters::level(harm, p, self.account_proto.uint(&[6, filters::section(harm), p.field()]), filter, &age)).collect();
        for (k, (&place, &current)) in Place::ALL.iter().zip(&levels).enumerate() {
            let title = match place {
                Place::FriendDm => "Direct messages from friends",
                Place::OtherDm => "Direct messages from others",
                Place::Server => "Messages in server channels",
            };
            // The server row offers Show (when you may) and Blur, and only
            // to those allowed to see such media at all.
            let options: Vec<u64> = match place {
                Place::Server if age.may_show() => vec![SHOW, BLUR],
                Place::Server => vec![BLUR],
                _ if age.may_show() => vec![SHOW, BLUR, BLOCK],
                _ => vec![BLUR, BLOCK],
            };
            let enabled = ready && !(place == Place::Server && !age.nsfw_allowed);
            if let Some(v) = level_row(&mut child, t, (harm, k), title, current, &options, enabled) {
                pick = Some((place, v));
            }
        }
        child.add_space(16.0);
        let about = if harm == GORE {
            "Helps detect image-based media that may contain violent or potentially disturbing visual content."
        } else {
            "Helps detect image-based media that may contain sexually explicit or suggestive material involving adults."
        };
        child.add(egui::Label::new(egui::RichText::new(crate::i18n::tr(about)).size(14.0).line_height(Some(18.0)).color(t.text_muted)).wrap());
        let bottom = child.min_rect().bottom().max(if side { tab_rects_bottom(top) } else { 0.0 });
        ui.allocate_rect(Rect::from_min_max(pos2(left, ui.cursor().top()), pos2(left + full, bottom)), Sense::hover());
        ui.add_space(24.0);

        if let Some((place, v)) = pick {
            if v == SHOW && age.show_locked() {
                self.toast(crate::i18n::tr("Some settings can only be changed if you’re in the adult age group."), false);
                return;
            }
            // Discord saves all three places together (the defaults made real).
            let mut patch = None;
            for (&p, &current) in Place::ALL.iter().zip(&levels) {
                let value = if p == place { v } else { current };
                match self.account_proto.set(&[6, filters::section(harm), p.field()], Leaf::Enum(value)) {
                    Ok(next) => patch = Some(next),
                    Err(e) => {
                        self.toast(crate::i18n::trf("Couldn't change that setting: {e}", &[("e", &e.to_string())]), true);
                        return;
                    }
                }
            }
            self.apply_proto_settings();
            if let (Some(patch), false) = (patch, self.demo) {
                self.api("us:proto", reqwest::Method::PATCH, "/users/@me/settings-proto/1", Some(serde_json::json!({ "settings": patch })));
            }
            // What the new filters hide that was never scanned is asked about
            // (Discord web does so for the open channel).
            if let Some(c) = self.current_channel {
                self.ask_loaded_scans(c);
            }
        }
    }
}

/// A forum card's picture under the filters: the grey box, with the
/// warning when it was flagged (the card itself opens the post).
pub(super) fn covered_thumb(ui: &Ui, t: &Theme, rect: Rect, scan: Scan) {
    ui.painter().rect_filled(rect, 8.0, spoiler_colors(t).0);
    if scan == Scan::Flagged {
        let size = if rect.width() < 100.0 { 24.0 } else { 32.0 };
        egui::Image::new(super::add_server::tinted_svg("sensitive-warning", WARNING_ICON, Color32::WHITE)).paint_at(ui, Rect::from_center_size(rect.center(), vec2(size, size)));
    }
}

/// `v` hashed into `0..n`: a reveal key that follows the media.
fn slot(v: impl std::hash::Hash, n: usize) -> usize {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish() as usize % n
}

/// Where the tab column ends (two tabs, 56 px apart).
fn tab_rects_bottom(top: f32) -> f32 {
    top + 13.0 + 56.0 + 36.0
}

/// The `api` tag of a scan request.
pub(crate) const SCAN_TAG: &str = "sensitive-scan:";

/// Discord's info notice above the filters where showing needs the adult
/// age group (Discord's "Confirm Age" opens its age check, which RustCord
/// leaves to Discord's own apps).
fn age_notice(ui: &mut Ui, t: &Theme) {
    let blue = Color32::from_rgb(88, 101, 242);
    egui::Frame::none()
        .fill(crate::style::rgba(88, 101, 242, 26))
        .stroke(Stroke::new(1.0_f32, blue))
        .rounding(8.0)
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 7.0, blue);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, "i", crate::style::bold_font(11.0), Color32::WHITE);
                ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr("Some settings can only be changed if you’re in the adult age group.")).size(14.0).color(t.text_normal)).wrap());
            });
        });
    ui.add_space(16.0);
}

/// The icon and name of a level.
fn level_label(level: u64) -> (&'static str, Lead) {
    match level {
        SHOW => ("Show", Lead::Glyph(icon::EYE)),
        BLOCK => ("Block", Lead::Glyph(icon::DENY)),
        _ => ("Blur", Lead::Image),
    }
}

#[derive(Clone, Copy)]
enum Lead {
    Glyph(&'static str),
    /// Discord's ImageIcon.
    Image,
}

fn paint_lead(ui: &Ui, lead: Lead, center: egui::Pos2, color: Color32) {
    let r = Rect::from_center_size(center, vec2(16.0, 16.0));
    match lead {
        Lead::Glyph(g) => {
            ui.painter().text(center, Align2::CENTER_CENTER, g, icon_font(16.0), color);
        }
        Lead::Image => {
            egui::Image::new(super::add_server::tinted_svg("sensitive-image", IMAGE_ICON, color)).paint_at(ui, r);
        }
    }
}

/// One place's row: its name, and on the right Discord's bare dropdown (the
/// level's icon and name, a chevron). Some(level) when another is picked.
fn level_row(ui: &mut Ui, t: &Theme, salt: (u8, usize), title: &str, current: u64, options: &[u64], enabled: bool) -> Option<u64> {
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, 49.0), Sense::hover());
    ui.painter().hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1.0_f32, t.border_subtle));
    let title_color = if enabled { t.header_primary } else { t.text_muted };
    let field = Rect::from_min_size(pos2(row.right() - 140.0, row.top() + 4.0), vec2(140.0, 40.0));
    let title_w = (field.left() - row.left() - 8.0).max(40.0);
    let title_galley = ui.painter().layout(crate::i18n::tr(title).to_string(), medium(16.0), title_color, title_w);
    ui.painter().galley(pos2(row.left(), row.center().y - 0.5 - title_galley.size().y / 2.0), title_galley, title_color);

    let id = ui.id().with(("sensitive-level", salt));
    let resp = ui.interact(field, id, if enabled { Sense::click() } else { Sense::hover() });
    let open = enabled && ui.memory(|m| m.is_popup_open(id));
    if enabled && resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let color = if !enabled {
        t.text_muted
    } else if resp.hovered() || open {
        t.header_primary
    } else {
        t.interactive_normal.lerp_to_gamma(t.header_primary, 0.5)
    };
    let (name, lead) = level_label(current);
    paint_lead(ui, lead, pos2(field.left() + 21.0, field.center().y), color);
    ui.painter().text(pos2(field.left() + 37.0, field.center().y), Align2::LEFT_CENTER, crate::i18n::tr(name), FontId::proportional(16.0), color);
    // (Discord turns the chevron up while the list is open.)
    let chevron = if open { super::voice_menu::CHEVRON_UP } else { icon::CHEVRON_DOWN };
    ui.painter().text(pos2(field.right() - 16.0, field.center().y), Align2::CENTER_CENTER, chevron, icon_font(18.0), color);
    if !enabled {
        return None;
    }
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if !open {
        return None;
    }
    let mut pick = None;
    let order = ui.layer_id().order.max(egui::Order::Foreground);
    let area = egui::Area::new(id).order(order).fixed_pos(field.left_bottom() + vec2(0.0, 4.0)).constrain(true).show(ui.ctx(), |ui| {
        egui::Frame::none()
            .fill(t.bg_floating)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .rounding(8.0)
            .shadow(egui::epaint::Shadow { offset: vec2(0.0, 2.0), blur: 8.0, spread: 0.0, color: Color32::from_black_alpha(41) })
            .inner_margin(4.0)
            .show(ui, |ui| {
                ui.set_width(140.0 - 10.0);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                for &level in options {
                    if option_row(ui, t, level, level == current).clicked() {
                        ui.memory_mut(|m| m.close_popup());
                        if level != current {
                            pick = Some(level);
                        }
                    }
                }
            });
    });
    let (host, list) = (ui.layer_id(), area.response.layer_id);
    if host.order == list.order {
        ui.ctx().set_sublayer(host, list);
    }
    if (area.response.clicked_elsewhere() && !resp.clicked()) || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.memory_mut(|m| m.close_popup());
    }
    pick
}

/// One level in the open list: its icon and name; the chosen one has
/// Discord's filled brand check.
fn option_row(ui: &mut Ui, t: &Theme, level: u64, selected: bool) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
    let fill = if selected {
        overlay(0.2)
    } else if resp.hovered() {
        t.bg_selected
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    let (name, lead) = level_label(level);
    paint_lead(ui, lead, pos2(rect.left() + 16.0, rect.center().y), t.header_primary);
    ui.painter().text(pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, crate::i18n::tr(name), FontId::proportional(16.0), t.header_primary);
    if selected {
        let c = pos2(rect.right() - 18.0, rect.center().y);
        ui.painter().circle_filled(c, 9.0, t.accent);
        super::select::paint_tick(ui.painter(), c, 14.0, Color32::WHITE);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

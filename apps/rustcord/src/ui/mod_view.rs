//! Mod View: one member as a moderator sees them, in a panel beside the chat
//! (Discord's member mod view sidebar, opened by "Open in Mod View" on a
//! member, or from Server Settings → Members).
//!
//! A card with their name and the Message, Kick, Ban, Timeout and Copy ID
//! buttons, over three pages: the overview (signals, server activity, mod
//! permissions, roles, account), every permission they hold and which roles
//! grant it, and the audit log entries about them. What it shows is asked
//! for as it opens and on Refresh, the way Discord web asks: the member,
//! `POST …/members/supplemental` (how they joined), one message search with
//! three tabs (messages, links, media) and the audit log filtered to them.

use super::{input, PERM_GROUPS};
use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::style::{bold_font, medium, overlay, Theme};
use crate::ui::moderation::{ModPanel, ModView};
use discord::http::SearchQuery;
use discord::model::{permissions, Id, User};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Order, Pos2, Rect, Rounding, ScrollArea, Sense, Stroke, Ui};
use reqwest::Method;
use serde_json::{json, Value};

/// The panel's width (Discord's 472 px sidebar).
pub const WIDTH: f32 = 472.0;

// Discord's icons (24 px view box unless said), from Discord web.
const CHAT: &[(bool, &str)] = &[(false, "M12 22a10 10 0 1 0-8.45-4.64c.13.19.11.44-.04.61l-2.06 2.37A1 1 0 0 0 2.2 22H12Z")];
const KICK: &[(bool, &str)] = &[
    (false, "M11.53 11A9.53 9.53 0 0 0 2 20.53c0 .81.66 1.47 1.47 1.47h.22c.24 0 .44-.17.5-.4.29-1.12.84-2.17 1.32-2.91.14-.21.43-.1.4.15l-.25 2.61c-.03.3.2.55.5.55h7.63c.12 0 .17-.31.06-.36C12.82 21.14 12 20.22 12 19a3 3 0 0 1 3-3h5.02c.38 0 .61-.4.4-.72A9.52 9.52 0 0 0 12.47 11h-.94ZM12 10a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z"),
    (false, "M15 18a1 1 0 1 0 0 2h8a1 1 0 0 0 0-2h-8Z"),
];
const BAN: &[(bool, &str)] = &[(false, "M1.23 21.13a1 1 0 0 1 0-1.41l7.48-7.47c.2-.2.51-.2.7 0l2.13 2.12c.2.2.2.5 0 .7l-7.48 7.48a1 1 0 0 1-1.41 0l-1.42-1.42ZM7.76 7.76l8.48 8.49a2 2 0 0 0 2.83 0l3.54-3.54a2 2 0 0 0 0-2.83l-2.94-2.94.65-.66a1 1 0 0 0 0-1.4l-1.41-1.42a1 1 0 0 0-1.41 0l-.66.65-2.72-2.71a2 2 0 0 0-2.83 0L7.76 4.93a2 2 0 0 0 0 2.83Z")];
const WARNING: (bool, &str) = (true, "M18.09 14.63c.4-.7 1.43-.7 1.82 0l3.96 6.9c.38.66-.12 1.47-.91 1.47h-7.92c-.79 0-1.3-.81-.91-1.48l3.96-6.9Zm.46 1.87h.9c.3 0 .52.26.5.55l-.22 2.02c-.01.16-.17.26-.33.23a1.93 1.93 0 0 0-.8 0c-.16.03-.32-.07-.33-.23l-.21-2.02a.5.5 0 0 1 .5-.55ZM19 22a1 1 0 1 0 0-2 1 1 0 0 0 0 2Z");
const TIMEOUT: &[(bool, &str)] = &[
    (false, "M12 23c.08 0 .14-.08.11-.16a2.88 2.88 0 0 1 .29-2.31l2.2-3.85c.18-.3-.06-.73-.3-.97l-3-3A1 1 0 0 1 11 12V5a1 1 0 1 1 2 0v6.38c0 .13.05.26.15.35l2.56 2.56c.08.08.22.08.28-.02l.36-.64a3.06 3.06 0 0 1 5.3 0l.3.54c.22.38.78.31.86-.12A11 11 0 1 0 12 23Z"),
    WARNING,
];
const CHAT_WARNING: &[(bool, &str)] = &[
    (false, "M12.03 21.5c-.05.28-.27.5-.54.5H2.2a1 1 0 0 1-.75-1.66l2.06-2.37a.52.52 0 0 0 .04-.61 10 10 0 1 1 18.32-3.77c-.01.12-.17.14-.22.04a3.06 3.06 0 0 0-5.3 0l-3.95 6.9c-.19.32-.3.65-.37.98Z"),
    WARNING,
];
const ID: &[(bool, &str)] = &[
    (false, "M15.3 14.48c-.46.45-1.08.67-1.86.67h-1.39V9.2h1.39c.78 0 1.4.22 1.86.67.46.45.68 1.22.68 2.31 0 1.1-.22 1.86-.68 2.31Z"),
    (true, "M5 2a3 3 0 0 0-3 3v14a3 3 0 0 0 3 3h14a3 3 0 0 0 3-3V5a3 3 0 0 0-3-3H5Zm1 15h2.04V7.34H6V17Zm4-9.66V17h3.44c1.46 0 2.6-.42 3.38-1.25.8-.83 1.2-2.02 1.2-3.58s-.4-2.75-1.2-3.58c-.79-.83-1.92-1.25-3.38-1.25H10Z"),
];
const REFRESH: &[(bool, &str)] = &[(false, "M21 2a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-6a1 1 0 1 1 0-2h3.93A8 8 0 0 0 6.97 5.78a1 1 0 0 1-1.26-1.56A9.98 9.98 0 0 1 20 6V3a1 1 0 0 1 1-1ZM3 22a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1h6a1 1 0 1 1 0 2H5.07a8 8 0 0 0 11.96 2.22 1 1 0 1 1 1.26 1.56A9.99 9.99 0 0 1 4 18v3a1 1 0 0 1-1 1Z")];
const LINK: &[(bool, &str)] = &[
    (false, "M16.32 14.72a1 1 0 0 1 0-1.41l2.51-2.51a3.98 3.98 0 0 0-5.62-5.63l-2.52 2.51a1 1 0 0 1-1.41-1.41l2.52-2.52a5.98 5.98 0 0 1 8.45 8.46l-2.52 2.51a1 1 0 0 1-1.41 0ZM7.68 9.29a1 1 0 0 1 0 1.41l-2.52 2.51a3.98 3.98 0 1 0 5.63 5.63l2.51-2.52a1 1 0 0 1 1.42 1.42l-2.52 2.51a5.98 5.98 0 0 1-8.45-8.45l2.51-2.51a1 1 0 0 1 1.42 0Z"),
    (false, "M14.7 10.7a1 1 0 0 0-1.4-1.4l-4 4a1 1 0 1 0 1.4 1.4l4-4Z"),
];
const MEDIA: &[(bool, &str)] = &[
    (false, "M4 8v7.5a.5.5 0 0 1-.5.5H3a1 1 0 0 1-1-1V8a6 6 0 0 1 6-6h7a1 1 0 0 1 1 1v.5a.5.5 0 0 1-.5.5H8a4 4 0 0 0-4 4Z"),
    (true, "M6 9a3 3 0 0 1 3-3h10a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3V9Zm13.8 9.79L16.82 15a2 2 0 0 0-3.14 0l-2.09 2.65-.13-.16a1.5 1.5 0 0 0-2.36.05l-.95 1.26a.75.75 0 0 0 .6 1.2h10.46c.62 0 .97-.72.59-1.21ZM11.73 8.3c.57-.56 1.52-.01 1.33.77a.8.8 0 0 0 .55.96c.77.22.77 1.3 0 1.53a.8.8 0 0 0-.55.96c.19.77-.76 1.32-1.33.76a.8.8 0 0 0-1.1 0c-.58.56-1.53.01-1.33-.76a.8.8 0 0 0-.56-.96c-.77-.22-.77-1.31 0-1.53a.8.8 0 0 0 .56-.96c-.2-.78.75-1.33 1.32-.77.31.3.8.3 1.11 0Z"),
];
const SHIELD_USER: &[(bool, &str)] = &[(false, "M20.3 5.41h-.39c-.84 0-1.52-.65-1.52-1.46v-.3c0-.9-.77-1.65-1.71-1.65H7.31c-.94 0-1.71.74-1.71 1.65v.3c0 .81-.68 1.46-1.52 1.46H3.7c-.94 0-1.7.73-1.7 1.64v3.52l.01.49c.05 3.11.94 4.69 2.92 6.63C6.72 19.46 11.58 22 11.99 22c.41 0 5.27-2.54 7.06-4.31 1.98-1.95 2.92-3.53 2.92-6.63L22 7.05c0-.9-.76-1.64-1.7-1.64Zm-8.32.03a3.15 3.15 0 1 1-.01 6.3 3.15 3.15 0 0 1 .01-6.3Zm4.52 11.67c-.97.68-2.86 1.62-3.87 2.11-.42.2-.91.2-1.33 0a40.17 40.17 0 0 1-3.82-2.1.87.87 0 0 1-.37-.85c.42-2.69 2.46-3.21 4.89-3.21 2.43 0 4.4.68 4.87 3.08a.97.97 0 0 1-.38.98l.01-.01Z")];
const SHIELD_LOCK: &[(bool, &str)] = &[(false, "M20.3 5.41h-.39c-.84 0-1.52-.65-1.52-1.46v-.3c0-.9-.77-1.65-1.71-1.65H7.31c-.94 0-1.71.74-1.71 1.65v.3c0 .81-.68 1.46-1.52 1.46H3.7c-.94 0-1.7.73-1.7 1.64v3.52l.01.49c.05 3.11.94 4.69 2.92 6.63C6.72 19.46 11.58 22 11.99 22c.41 0 5.27-2.54 7.06-4.31 1.98-1.95 2.92-3.53 2.92-6.63L22 7.05c0-.9-.76-1.64-1.7-1.64Zm-7.48 5.03c-.18.07-.29.25-.23.44l.6 4.65a.46.46 0 0 1-.45.51h-1.45a.46.46 0 0 1-.45-.51l.6-4.65c.05-.17-.02-.37-.19-.44a2.08 2.08 0 1 1 1.57 0Z")];
const CIRCLE_PLUS: &[(bool, &str)] = &[(true, "M12 23a11 11 0 1 0 0-22 11 11 0 0 0 0 22Zm0-17a1 1 0 0 1 1 1v4h4a1 1 0 1 1 0 2h-4v4a1 1 0 1 1-2 0v-4H7a1 1 0 1 1 0-2h4V7a1 1 0 0 1 1-1Z")];
const CHECK: &[(bool, &str)] = &[(true, "M22.06 4.94a1.5 1.5 0 0 1 0 2.12l-12 12a1.5 1.5 0 0 1-2.12 0l-6-6a1.5 1.5 0 0 1 2.12-2.12L9 15.88 19.94 4.94a1.5 1.5 0 0 1 2.12 0Z")];
const CROSS: &[(bool, &str)] = &[(false, "M18.94 21.06a1.5 1.5 0 1 0 2.12-2.12L14.12 12l6.94-6.94a1.5 1.5 0 1 0-2.12-2.12L12 9.88 5.06 2.94a1.5 1.5 0 1 0-2.12 2.12L9.88 12l-6.94 6.94a1.5 1.5 0 1 0 2.12 2.12L12 14.12l6.94 6.94Z")];
const CLOSE: &[(bool, &str)] = &[(false, "M17.3 18.7a1 1 0 0 0 1.4-1.4L13.42 12l5.3-5.3a1 1 0 0 0-1.42-1.4L12 10.58l-5.3-5.3a1 1 0 0 0-1.4 1.42L10.58 12l-5.3 5.3a1 1 0 1 0 1.42 1.4L12 13.42l5.3 5.3Z")];
const CLYDE: &[(bool, &str)] = &[(false, "M19.73 4.87a18.2 18.2 0 0 0-4.6-1.44c-.21.4-.4.8-.58 1.21-1.69-.25-3.4-.25-5.1 0-.18-.41-.37-.82-.59-1.2-1.6.27-3.14.75-4.6 1.43A19.04 19.04 0 0 0 .96 17.7a18.43 18.43 0 0 0 5.63 2.87c.46-.62.86-1.28 1.2-1.98-.65-.25-1.29-.55-1.9-.92.17-.12.32-.24.47-.37 3.58 1.7 7.7 1.7 11.28 0l.46.37c-.6.36-1.25.67-1.9.92.35.7.75 1.35 1.2 1.98 2.03-.63 3.94-1.6 5.64-2.87.47-4.87-.78-9.09-3.3-12.83ZM8.3 15.12c-1.1 0-2-1.02-2-2.27 0-1.24.88-2.26 2-2.26s2.02 1.02 2 2.26c0 1.25-.89 2.27-2 2.27Zm7.4 0c-1.1 0-2-1.02-2-2.27 0-1.24.88-2.26 2-2.26s2.02 1.02 2 2.26c0 1.25-.88 2.27-2 2.27Z")];
const GROUP_PLUS: &[(bool, &str)] = &[
    (false, "M14.5 8a3 3 0 1 0-2.7-4.3c-.2.4.06.86.44 1.12a5 5 0 0 1 2.14 3.08c.01.06.06.1.12.1ZM16.62 13.17c-.22.29-.65.37-.92.14-.34-.3-.7-.57-1.09-.82-.52-.33-.7-1.05-.47-1.63.11-.27.2-.57.26-.87.11-.54.55-1 1.1-.92 1.6.2 3.04.92 4.15 1.98.3.27-.25.95-.65.95a3 3 0 0 0-2.38 1.17ZM15.19 15.61c.13.16.02.39-.19.39a3 3 0 0 0-1.52 5.59c.2.12.26.41.02.41h-8a.5.5 0 0 1-.5-.5v-2.1c0-.25-.31-.33-.42-.1-.32.67-.67 1.58-.88 2.54a.2.2 0 0 1-.2.16A1.5 1.5 0 0 1 2 20.5a7.5 7.5 0 0 1 13.19-4.89ZM9.5 12a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z"),
    (false, "M19 14a1 1 0 0 1 1 1v3h3a1 1 0 0 1 0 2h-3v3a1 1 0 0 1-2 0v-3h-3a1 1 0 1 1 0-2h3v-3a1 1 0 0 1 1-1Z"),
];
const BOOK_CHECK: &[(bool, &str)] = &[(false, "M15 2a3 3 0 0 1 3 3v12H5.5a1.5 1.5 0 0 0 0 3h14a.5.5 0 0 0 .5-.5V5h1a1 1 0 0 1 1 1v15a1 1 0 0 1-1 1H5a3 3 0 0 1-3-3V5a3 3 0 0 1 3-3h10Zm-.3 5.7a1 1 0 0 0-1.4-1.4L9 10.58l-2.3-2.3a1 1 0 0 0-1.4 1.42l3 3a1 1 0 0 0 1.4 0l5-5Z")];
const CHEVRON_RIGHT: &[(bool, &str)] = &[(false, "M8.3 3.3a1 1 0 0 0 0 1.4l7.29 7.3-7.3 7.3a1 1 0 1 0 1.42 1.4l8-8a1 1 0 0 0 0-1.4l-8-8a1 1 0 0 0-1.42 0Z")];
const CHEVRON_SMALL_RIGHT: &[(bool, &str)] = &[(false, "M9.3 5.3a1 1 0 0 0 0 1.4l5.29 5.3-5.3 5.3a1 1 0 1 0 1.42 1.4l6-6a1 1 0 0 0 0-1.4l-6-6a1 1 0 0 0-1.42 0Z")];
const ARROW_LEFT: &[(bool, &str)] = &[(false, "M3.3 11.3a1 1 0 0 0 0 1.4l5 5a1 1 0 0 0 1.4-1.4L6.42 13H20a1 1 0 1 0 0-2H6.41l3.3-3.3a1 1 0 0 0-1.42-1.4l-5 5Z")];
/// Mod View's own title icon (16 px view box).
const MOD_VIEW: &[(bool, &str)] = &[
    (false, "M8 6.66659C9.47275 6.66659 10.6667 5.47268 10.6667 3.99992C10.6667 2.52716 9.47275 1.33325 8 1.33325C6.52724 1.33325 5.33333 2.52716 5.33333 3.99992C5.33333 5.47268 6.52724 6.66659 8 6.66659Z"),
    (false, "M7.67717 7.33325C4.16709 7.33325 1.32161 10.1787 1.32161 13.6888C1.32161 14.2288 1.75938 14.6666 2.29939 14.6666H2.44652C2.60638 14.6666 2.74261 14.5527 2.78231 14.3979C2.97253 13.656 3.34264 12.9517 3.66169 12.4585C3.75185 12.3191 3.94872 12.3955 3.9322 12.5607L3.75826 14.3001C3.73864 14.4963 3.89273 14.6666 4.08994 14.6666H10.1602C9.75 13.8828 9.74609 12.9922 9.71094 12.7266V12.0664C9.71094 11.8086 9.84375 11.2539 10.2109 10.9648C10.4926 10.7431 10.9084 10.4775 11.1914 10.2969C11.3906 10.168 11.8047 9.91016 12.0234 9.78516C12.4023 9.58594 12.5625 9.5 13.082 9.5C12.2578 8.48047 10.4879 7.33325 8.29939 7.33325H7.67717Z"),
    (true, "M11.0366 11.5588C10.8379 11.6803 10.7166 11.8965 10.7166 12.1294V12.7063C10.7166 14.1173 11.5476 15.396 12.8371 15.9691C12.9294 16.0102 13.0348 16.0102 13.1271 15.9691C14.4166 15.396 15.2476 14.1173 15.2476 12.7063V12.1294C15.2476 11.8965 15.1263 11.6803 14.9275 11.5588L13.3759 10.6106C13.1341 10.4628 12.8301 10.4628 12.5883 10.6106L11.0366 11.5588ZM11.4718 12.1779L12.9821 11.2549V13.2647H11.5276C11.4909 13.0831 11.4718 12.8962 11.4718 12.7063V12.1779ZM12.9821 15.201L12.9821 13.2647H14.4366C14.2698 14.0894 13.7393 14.805 12.9821 15.201Z"),
];

const KICK_MEMBERS: u64 = 1 << 1;
const BAN_MEMBERS: u64 = 1 << 2;
const MANAGE_GUILD: u64 = 1 << 5;
const VIEW_AUDIT_LOG: u64 = 1 << 7;
const MANAGE_NICKNAMES: u64 = 1 << 27;
const MODERATE_MEMBERS: u64 = 1 << 40;
/// Who may open Mod View: any one of these (Discord's list).
const MOD_VIEW_PERMS: u64 = permissions::ADMINISTRATOR | MANAGE_GUILD | BAN_MEMBERS | KICK_MEMBERS | MODERATE_MEMBERS | permissions::MANAGE_ROLES | MANAGE_NICKNAMES;
/// Every permission Discord has: bits 0 to 53 but 47 ("All (53)").
const ALL_PERMS: u64 = ((1u64 << 54) - 1) & !(1u64 << 47);
/// The ones a moderator looks for ("Mod Permissions").
const MOD_PERMS: u64 = (1 << 4) | (1 << 28) | (1 << 43) | (1 << 30) | (1 << 29) | (1 << 5) | (1 << 1) | (1 << 2) | (1 << 40) | (1 << 17) | (1 << 13) | (1 << 34) | (1 << 44) | (1 << 33) | (1 << 3);
/// "Elevated": the ones a server's 2FA requirement covers (Kick, Ban,
/// Administrator, Manage Channels / Server / Roles / Messages / Threads,
/// Timeout).
const ELEVATED: u64 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 28) | (1 << 13) | (1 << 34) | (1 << 40);
/// Discord's positive status green (ticks, "No Mod Permissions").
const POSITIVE: Color32 = Color32::from_rgb(0x23, 0xa5, 0x5a);
/// Discord's Media tab: these file types.
const MEDIA_EXTENSIONS: [&str; 12] = ["png", "jpg", "webp", "mov", "mp4", "qt", "gif", "mp3", "wav", "flac", "ogg", "opus"];
/// Audit log entries Discord never folds together.
const UNFOLDED: [u64; 8] = [72, 73, 74, 75, 26, 27, 28, 121];

fn tag(what: &str, v: &ModView) -> String {
    format!("modview:{what}:{}:{}", v.guild, v.user.id)
}

/// One of Discord's icons, `paths` in a `view` px view box, painted in `rect`.
fn svg(ui: &Ui, key: &str, view: u32, paths: &[(bool, &str)], rect: Rect, color: Color32) {
    let src = crate::ui::settings_icons::shape(&format!("modview-{key}"), &format!("0 0 {view} {view}"), paths, color);
    egui::Image::new(src).show_loading_spinner(false).paint_at(ui, rect);
}

/// The search tabs' body: one result each, but exact totals.
fn counts_body(user: Id) -> Value {
    let one = |extra: Value| {
        let mut q = json!({ "author_id": [user.to_string()], "limit": 1, "cursor": null });
        if let (Some(q), Some(extra)) = (q.as_object_mut(), extra.as_object()) {
            q.extend(extra.clone());
        }
        q
    };
    json!({
        "tabs": {
            "messages": one(json!({})),
            "links": one(json!({ "has": ["link"] })),
            "media": one(json!({ "attachment_extension": MEDIA_EXTENSIONS })),
        },
        "track_exact_total_hits": true,
        "include_nsfw": true,
    })
}

/// Entries about the same thing by the same person within half an hour
/// count (and show) as one, as Discord's audit log folds them. `entries`
/// come newest first; so do the groups (each its first entry's index).
fn fold_audit(entries: &[Value]) -> Vec<usize> {
    let mut groups: Vec<(usize, u64, usize)> = Vec::new();
    for i in (0..entries.len()).rev() {
        let e = &entries[i];
        let at = Id::from_value(&e["id"]).map_or(0, |id| id.timestamp_ms());
        let kind = e["action_type"].as_u64().unwrap_or(0);
        let foldable = !UNFOLDED.contains(&kind) && !(40..=42).contains(&kind) && kind != 21;
        if let Some((first, start, count)) = groups.last_mut() {
            let f = &entries[*first];
            let same = f["action_type"] == e["action_type"] && f["target_id"] == e["target_id"] && f["user_id"] == e["user_id"] && f["options"] == e["options"];
            if foldable && *count < 50 && same && at.saturating_sub(*start) < 30 * 60 * 1000 {
                *count += 1;
                continue;
            }
        }
        groups.push((i, at, 1));
    }
    groups.into_iter().rev().map(|(i, _, _)| i).collect()
}

/// "3d 4h 5m 6s" until `until` (Discord's timeout countdown).
fn countdown(secs: i64) -> String {
    let s = secs.max(1);
    let (d, h, m, s) = (s / 86_400, s / 3600 % 24, s / 60 % 60, s % 60);
    let mut out = Vec::new();
    for (n, unit) in [(d, "d"), (h, "h"), (m, "m"), (s, "s")] {
        if n > 0 || !out.is_empty() {
            out.push(format!("{n}{unit}"));
        }
    }
    out.join(" ")
}

/// A date as Discord's Mod View writes it ("Dec 7, 2026").
fn short_date(unix: i64) -> String {
    crate::dates::local(unix).map(|d| crate::dates::format(&d, crate::dates::Format::ShortMonthDate)).unwrap_or_default()
}

/// A row's right-hand side.
enum Right {
    Text(String),
    /// Counting.
    Spin,
    /// A green tick or a red cross.
    Pass(bool),
    /// In red ("This is Awkward").
    Error(String),
}

/// A role chip: its colour's dot and its name (Discord's role pill).
fn role_pill(ui: &Ui, t: &Theme, at: Pos2, name: &str, color: u32) -> Rect {
    let galley = ui.painter().layout_no_wrap(name.to_string(), medium(12.0), t.header_primary);
    let r = Rect::from_min_size(at, vec2(galley.size().x + 26.0, 22.0));
    ui.painter().rect_filled(r, 4.0, overlay(0.12));
    let dot = if color == 0 { t.interactive_normal } else { Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8) };
    ui.painter().circle_filled(pos2(r.left() + 11.0, r.center().y), 4.0, dot);
    ui.painter().galley(pos2(r.left() + 19.0, r.center().y - galley.size().y / 2.0), galley, t.header_primary);
    r
}

impl RustCord {
    /// Whether you may open Mod View in `guild`.
    pub fn can_mod_view(&self, guild: Id) -> bool {
        self.store.has_perm(guild, MOD_VIEW_PERMS)
    }

    /// Open Mod View on `user` in `guild` (beside that server's chat).
    pub fn open_mod_view(&mut self, guild: Id, user: User) {
        if !self.can_mod_view(guild) {
            return;
        }
        if self.current_guild != Some(guild) {
            self.select_guild(Some(guild));
        }
        // The panel takes the member list's place; search results would hide it.
        self.search = None;
        let member = self.member_search_hit(guild, user.id).cloned();
        self.moderation.view = Some(ModView {
            guild,
            user,
            panel: ModPanel::Info,
            member,
            gone: false,
            join: None,
            counts: None,
            recount: None,
            audit: None,
            refreshing_until: 0.0,
            perm_search: String::new(),
        });
        self.mod_view_load();
    }

    /// Ask for everything the panel shows (as it opens, and on Refresh).
    fn mod_view_load(&mut self) {
        let Some(v) = self.moderation.view.as_mut() else { return };
        let (g, u) = (v.guild, v.user.id);
        v.counts = None;
        v.recount = None;
        let (counts, audit, join) = (tag("counts", v), tag("audit", v), tag("join", v));
        let can_audit = self.store.has_perm(g, VIEW_AUDIT_LOG);
        if let Some(v) = self.moderation.view.as_mut() {
            v.audit = (!can_audit).then(|| Err(String::new()));
        }
        self.mod_view_fetch(g, u);
        self.api(&join, Method::POST, format!("/guilds/{g}/members/supplemental"), Some(json!({ "user_ids": [u.to_string()] })));
        self.api(&counts, Method::POST, format!("/guilds/{g}/messages/search/tabs"), Some(counts_body(u)));
        if can_audit {
            self.api(&audit, Method::GET, format!("/guilds/{g}/audit-logs?limit=50&target_id={u}"), None);
        }
    }

    /// Take the answers that came.
    fn mod_view_poll(&mut self, now: f64) {
        let Some(v) = self.moderation.view.as_ref() else { return };
        let (g, u) = (v.guild, v.user.id);
        let (counts, audit, join) = (tag("counts", v), tag("audit", v), tag("join", v));
        if let Some(r) = self.api_take(&join) {
            let entry = r.ok().and_then(|list| list.as_array()?.iter().find(|e| Id::from_value(&e["user_id"]) == Some(u)).cloned());
            if let Some(v) = self.moderation.view.as_mut() {
                v.join = entry;
            }
        }
        if let Some(r) = self.api_take(&audit) {
            if let Some(v) = self.moderation.view.as_mut() {
                v.audit = Some(r);
            }
        }
        if let Some(r) = self.api_take(&counts) {
            let Some(v) = self.moderation.view.as_mut() else { return };
            match r {
                Ok(body) if body["tabs"].is_object() => {
                    let n = |tab: &str| body["tabs"][tab]["total_results"].as_u64().unwrap_or(0);
                    v.counts = Some([n("messages"), n("links"), n("media")]);
                }
                // 202: still indexing. Discord asks again when told, five times at most.
                Ok(body) => {
                    let tries = v.recount.map_or(0, |(_, n)| n) + 1;
                    if tries > 5 {
                        v.counts = Some([0; 3]);
                        v.recount = None;
                    } else {
                        let wait = body["retry_after"].as_f64().filter(|w| *w > 0.0).unwrap_or(5.0);
                        v.recount = Some((now + wait, tries));
                    }
                }
                Err(_) => v.counts = Some([0; 3]),
            }
        }
        if let Some((_, tries)) = self.moderation.view.as_ref().and_then(|v| v.recount).filter(|(at, _)| now >= *at) {
            if let Some(v) = self.moderation.view.as_mut() {
                v.recount = Some((f64::INFINITY, tries));
            }
            self.api(&counts, Method::POST, format!("/guilds/{g}/messages/search/tabs"), Some(counts_body(u)));
        }
    }

    /// Mod View is showing (beside this server's chat).
    pub fn mod_view_shown(&self) -> bool {
        self.moderation.view.as_ref().is_some_and(|v| Some(v.guild) == self.current_guild)
    }

    /// Their roles in the server (from the store, which the role buttons
    /// change at once), highest first.
    fn mod_view_roles(&self, g: Id, u: Id) -> Vec<&discord::model::Role> {
        let Some(gs) = self.store.guilds.get(&g) else { return Vec::new() };
        let ids = self.store.members.get(&(g, u)).map(|m| m.roles.as_slice()).unwrap_or(&[]);
        let mut roles: Vec<_> = gs.guild.roles.iter().filter(|r| r.id != g && ids.contains(&r.id)).collect();
        roles.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
        roles
    }

    /// Their server-wide permissions: everything for the owner and
    /// administrators.
    fn mod_view_perms(&self, g: Id, u: Id) -> u64 {
        let Some(gs) = self.store.guilds.get(&g) else { return 0 };
        if gs.guild.owner_id == Some(u) {
            return u64::MAX;
        }
        let ids = self.store.members.get(&(g, u)).map(|m| m.roles.as_slice()).unwrap_or(&[]);
        let p = gs.guild.roles.iter().filter(|r| r.id == g || ids.contains(&r.id)).fold(0, |p, r| p | r.permission_bits());
        if p & permissions::ADMINISTRATOR != 0 {
            u64::MAX
        } else {
            p
        }
    }

    /// The panel, beside the chat (chat_side_panel).
    pub(crate) fn mod_view_ui(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        self.mod_view_poll(now);
        let Some(v) = self.moderation.view.as_ref() else { return };
        let (g, user, panel) = (v.guild, v.user.clone(), v.panel);
        if !self.store.guilds.contains_key(&g) || !self.can_mod_view(g) {
            self.moderation.view = None;
            return;
        }
        let t = self.theme.clone();
        // Esc: back to the overview, or closed from it (Discord's binding),
        // unless something on top takes it.
        let free = !ui.ctx().memory(|m| m.any_popup_open()) && !self.server_settings_is_open() && !self.mod_dialog_open();
        if free && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.mod_view_back();
            return;
        }
        let full = ui.max_rect().shrink(8.0);
        let mut close = false;
        let mut act: Option<&'static str> = None;
        let card = self.mod_view_card(ui, &t, full, g, &user, &mut close, &mut act);
        let body = Rect::from_min_max(pos2(full.left(), card.bottom() + 8.0), full.max);
        ui.painter().rect_filled(body, 8.0, t.bg_secondary);
        let header = Rect::from_min_size(body.min, vec2(body.width(), 48.0));
        ui.painter().rect_filled(header, Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 }, t.bg_tertiary);
        let mut back = false;
        let mut refresh = false;
        self.mod_view_header(ui, &t, header, panel, now, &mut back, &mut refresh);
        let inner = Rect::from_min_max(pos2(body.left(), header.bottom()), body.max);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("mod_view_body", g.0, user.id.0)).max_rect(inner));
        child.set_clip_rect(inner.intersect(ui.clip_rect()));
        let mut nav: Option<ModPanel> = None;
        let mut search: Option<u8> = None;
        ScrollArea::vertical().id_salt(("mod_view_scroll", panel as u8)).auto_shrink([false, false]).show(&mut child, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                match panel {
                    ModPanel::Info => self.mod_view_info(ui, &t, g, &user, &mut nav, &mut search),
                    ModPanel::Permissions => self.mod_view_permissions(ui, &t, g, &user),
                    ModPanel::AuditLog => self.mod_view_audit(ui, &t, g),
                }
            });
        });
        ui.advance_cursor_after_rect(ui.max_rect());

        if close {
            self.moderation.view = None;
            return;
        }
        if back {
            self.mod_view_back();
        }
        if refresh {
            if let Some(v) = self.moderation.view.as_mut() {
                v.refreshing_until = now + 1.0;
            }
            self.mod_view_load();
        }
        if let Some(p) = nav {
            if let Some(v) = self.moderation.view.as_mut() {
                v.panel = p;
            }
        }
        if let Some(which) = search {
            self.mod_view_search(g, &user, which);
        }
        self.mod_view_take_role_pick();
        match act {
            Some("message") => self.open_dm_with(user.id, String::new()),
            Some("copy") => ui.ctx().copy_text(user.id.to_string()),
            Some(a) => self.mod_view_action(g, user, a),
            None => {}
        }
    }

    /// Esc and the back arrow: the overview, or closed from it.
    fn mod_view_back(&mut self) {
        let Some(v) = self.moderation.view.as_mut() else { return };
        if v.panel == ModPanel::Info {
            self.moderation.view = None;
        } else {
            v.panel = ModPanel::Info;
        }
    }

    /// The card: their picture, name and username, ×, and the Message,
    /// Kick, Ban, Timeout and Copy ID buttons. Returns its rect.
    #[allow(clippy::too_many_arguments)]
    fn mod_view_card(&self, ui: &mut Ui, t: &Theme, full: Rect, g: Id, user: &User, close: &mut bool, act: &mut Option<&'static str>) -> Rect {
        let card = Rect::from_min_size(full.min, vec2(full.width(), 121.0));
        let p = ui.painter();
        p.rect_filled(card, 8.0, overlay(0.12));
        let top = Rect::from_min_size(card.min, vec2(card.width(), 72.0));
        p.rect_filled(top, Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 }, t.bg_tertiary);
        let av = Rect::from_min_size(pos2(top.left() + 8.0, top.top() + 12.0), vec2(48.0, 48.0));
        crate::ui::paint_avatar(ui, av, Some(user.avatar_or_default(96)), user.display_name());
        crate::ui::paint_status_dot(ui, pos2(av.right() - 6.0, av.bottom() - 6.0), 6.0, self.store.status_of(user.id), t.bg_tertiary);
        let name = self.store.name_in(Some(g), None, user);
        let text_clip = Rect::from_min_max(pos2(av.right() + 8.0, top.top()), pos2(top.right() - 44.0, top.bottom()));
        let pc = ui.painter_at(text_clip);
        pc.text(pos2(av.right() + 8.0, av.top() + 12.0), Align2::LEFT_CENTER, &name, medium(20.0), t.header_primary);
        pc.text(pos2(av.right() + 8.0, av.top() + 36.0), Align2::LEFT_CENTER, &user.username, medium(16.0), t.text_normal);
        let x = Rect::from_center_size(pos2(top.right() - 24.0, top.center().y), vec2(32.0, 32.0));
        let xr = ui.interact(x, egui::Id::new(("mod_view_close", user.id.0)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        svg(ui, "close", 24, CLOSE, Rect::from_center_size(x.center(), vec2(24.0, 24.0)), if xr.hovered() { t.interactive_hover } else { t.interactive_normal });
        *close |= xr.clicked();

        // The buttons: five equal cells, 48 px tall, a pixel apart.
        let is_me = Some(user.id) == self.store.me_id();
        let member = self.store.members.contains_key(&(g, user.id)) || self.moderation.view.as_ref().is_some_and(|v| v.member.is_some());
        let (kick, ban, timeout, timed_out) = self.mod_abilities(g, user);
        let mut cells: Vec<(&'static str, &str, &[(bool, &str)], bool)> = vec![("message", "Message", CHAT, !is_me)];
        if member {
            cells.push(("kick", "Kick", KICK, kick));
        }
        cells.push(("ban", "Ban", BAN, ban));
        if member {
            cells.push(if timed_out { ("untimeout", "Remove", TIMEOUT, timeout) } else { ("timeout", "Timeout", TIMEOUT, timeout) });
        }
        cells.push(("copy", "Copy ID", ID, true));
        let row = Rect::from_min_max(pos2(card.left(), top.bottom() + 1.0), card.max);
        let n = cells.len() as f32;
        let cw = (row.width() - (n - 1.0)) / n;
        for (i, (what, label, paths, enabled)) in cells.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(row.left() + i as f32 * (cw + 1.0), row.top()), vec2(cw, row.height()));
            let rounding = Rounding { nw: 0.0, ne: 0.0, sw: if i == 0 { 8.0 } else { 0.0 }, se: if i as f32 == n - 1.0 { 8.0 } else { 0.0 } };
            let resp = ui.interact(r, egui::Id::new(("mod_view_btn", what)), if enabled { Sense::click() } else { Sense::hover() }).on_hover_text(tr(label));
            let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
            ui.painter().rect_filled(r, rounding, t.bg_tertiary);
            if !enabled {
                ui.painter().rect_filled(r, rounding, overlay(0.12));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, rounding, overlay(0.06));
            }
            let color = if !enabled { t.interactive_muted } else if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
            svg(ui, what, 24, paths, Rect::from_center_size(r.center(), vec2(24.0, 24.0)), color);
            if resp.clicked() {
                *act = Some(what);
            }
        }
        card
    }

    /// The panel's header: "Mod View" (or ← Back), Refresh, and Esc.
    #[allow(clippy::too_many_arguments)]
    fn mod_view_header(&self, ui: &mut Ui, t: &Theme, header: Rect, panel: ModPanel, now: f64, back: &mut bool, refresh: &mut bool) {
        let y = header.center().y;
        if panel == ModPanel::Info {
            svg(ui, "title", 16, MOD_VIEW, Rect::from_min_size(pos2(header.left() + 16.0, y - 8.0), vec2(16.0, 16.0)), t.header_primary);
            ui.painter().text(pos2(header.left() + 40.0, y), Align2::LEFT_CENTER, tr("Mod View"), bold_font(16.0), t.header_primary);
        } else {
            let label = ui.painter().layout_no_wrap(tr("Back").to_string(), bold_font(16.0), t.header_primary);
            let r = Rect::from_min_size(pos2(header.left() + 12.0, y - 12.0), vec2(label.size().x + 32.0, 24.0));
            let resp = ui.interact(r, egui::Id::new("mod_view_back"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let color = if resp.hovered() { t.interactive_hover } else { t.header_primary };
            svg(ui, "back", 24, ARROW_LEFT, Rect::from_min_size(pos2(r.left(), y - 10.0), vec2(20.0, 20.0)), color);
            ui.painter().galley(pos2(r.left() + 28.0, y - label.size().y / 2.0), label, color);
            *back |= resp.clicked();
        }
        // Esc: the key cap, which closes too.
        let key = Rect::from_min_size(pos2(header.right() - 16.0 - 35.0, y - 11.5), vec2(35.0, 23.0));
        let kr = ui.interact(key, egui::Id::new("mod_view_esc"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        ui.painter().rect_filled(key, 4.0, overlay(if kr.hovered() { 0.28 } else { 0.2 }));
        ui.painter().text(key.center(), Align2::CENTER_CENTER, "Esc", bold_font(12.0), t.header_primary);
        *back |= kr.clicked();
        if panel == ModPanel::Info {
            let r = Rect::from_center_size(pos2(key.left() - 8.0 - 12.0, y), vec2(24.0, 24.0));
            let busy = self.moderation.view.as_ref().is_some_and(|v| v.refreshing_until > now);
            let resp = ui.interact(r, egui::Id::new("mod_view_refresh"), if busy { Sense::hover() } else { Sense::click() }).on_hover_text(tr("Refresh"));
            if busy {
                egui::Spinner::new().size(14.0).color(t.interactive_normal).paint_at(ui, r.shrink(4.0));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            } else {
                if resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, overlay(0.08));
                }
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                svg(ui, "refresh", 24, REFRESH, r.shrink(4.0), if resp.hovered() { t.interactive_hover } else { t.interactive_normal });
                *refresh |= resp.clicked();
            }
        }
    }

    /// A section's title over its rows.
    fn mod_view_label(ui: &mut Ui, t: &Theme, text: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, tr(text), medium(16.0), t.header_primary);
        ui.add_space(8.0);
    }

    /// One row of a section (Discord's 42 px "mod info item"): an icon, a
    /// name, what it says on the right, and a chevron when it opens
    /// something. `first`/`last` round the section's corners; `footer`
    /// adds a smaller line under it.
    #[allow(clippy::too_many_arguments)]
    fn mod_view_row(ui: &mut Ui, t: &Theme, icon: Option<(&str, &[(bool, &str)])>, name: &str, right: Right, nav: bool, first: bool, last: bool, footer: Option<&str>) -> egui::Response {
        let h = if footer.is_some() { 60.0 } else { 42.0 };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), if nav { Sense::click() } else { Sense::hover() });
        let resp = if nav { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
        if ui.is_rect_visible(r) {
            let rounding = Rounding { nw: if first { 8.0 } else { 0.0 }, ne: if first { 8.0 } else { 0.0 }, sw: if last { 8.0 } else { 0.0 }, se: if last { 8.0 } else { 0.0 } };
            ui.painter().rect_filled(r, rounding, if nav && resp.hovered() { t.bg_hover } else { t.bg_tertiary });
            let y = r.top() + 21.0;
            let mut x = r.left() + 12.0;
            if let Some((key, paths)) = icon {
                svg(ui, key, 24, paths, Rect::from_min_size(pos2(x, y - 8.0), vec2(16.0, 16.0)), t.header_primary);
                x += 24.0;
            }
            let mut right_edge = r.right() - 12.0;
            if nav {
                svg(ui, "chevron", 24, CHEVRON_RIGHT, Rect::from_min_size(pos2(right_edge - 16.0, y - 8.0), vec2(16.0, 16.0)), t.interactive_normal);
                right_edge -= 24.0;
            }
            match right {
                Right::Text(s) => {
                    ui.painter().text(pos2(right_edge, y), Align2::RIGHT_CENTER, s, bold_font(14.0), t.text_normal);
                }
                Right::Error(s) => {
                    ui.painter().text(pos2(right_edge, y), Align2::RIGHT_CENTER, s, bold_font(14.0), t.danger);
                }
                Right::Spin => {
                    egui::Spinner::new().size(16.0).color(t.text_link).paint_at(ui, Rect::from_min_size(pos2(right_edge - 16.0, y - 8.0), vec2(16.0, 16.0)));
                }
                Right::Pass(ok) => {
                    let (key, paths, color) = if ok { ("check", CHECK, POSITIVE) } else { ("cross", CROSS, t.danger) };
                    svg(ui, key, 24, paths, Rect::from_min_size(pos2(right_edge - 16.0, y - 8.0), vec2(16.0, 16.0)), color);
                }
            }
            ui.painter_at(Rect::from_min_max(r.min, pos2(right_edge - 60.0, r.bottom()))).text(pos2(x, y), Align2::LEFT_CENTER, tr(name), bold_font(14.0), t.header_primary);
            if let Some(f) = footer {
                ui.painter().text(pos2(x, r.top() + 44.0), Align2::LEFT_CENTER, f, medium(12.0), t.text_muted);
            }
        }
        if !last {
            ui.add_space(1.0);
        }
        resp
    }

    /// The overview: Signals, Server Activity, Mod Permissions, Roles, Account.
    fn mod_view_info(&self, ui: &mut Ui, t: &Theme, g: Id, user: &User, nav: &mut Option<ModPanel>, search: &mut Option<u8>) {
        let Some(v) = self.moderation.view.as_ref() else { return };
        let now = chrono::Utc::now().timestamp();
        let member = v.member.as_ref().filter(|_| !v.gone);

        // Signals: unusual DM activity, and a timeout running.
        let unusual = member.and_then(|m| crate::ui::moderation::unix_of(&m["unusual_dm_activity_until"])).or_else(|| {
            self.member_search_hit(g, user.id).and_then(|m| crate::ui::moderation::unix_of(&m["unusual_dm_activity_until"]))
        });
        let timeout = self.mod_timeout_until(g, user.id).filter(|_| !v.gone);
        if unusual.is_some() || timeout.is_some() {
            Self::mod_view_label(ui, t, "Signals");
            if let Some(at) = unusual {
                Self::mod_view_row(ui, t, Some(("chat-warning", CHAT_WARNING)), "Unusual DM Activity", Right::Text(short_date(at)), false, true, timeout.is_none(), None);
            }
            if let Some(until) = timeout {
                Self::mod_view_row(ui, t, Some(("timeout", TIMEOUT)), "Timed Out", Right::Text(countdown(until - now)), false, unusual.is_none(), true, None);
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
            ui.add_space(20.0);
        }

        // Server Activity: what they sent here, and the audit log about them.
        Self::mod_view_label(ui, t, "Server Activity");
        let counts = v.counts;
        let rows: [(&str, &str, &[(bool, &str)]); 3] = [("Messages", "chat", CHAT), ("Links", "link", LINK), ("Media", "media", MEDIA)];
        for (i, (name, key, paths)) in rows.into_iter().enumerate() {
            let n = counts.map(|c| c[i]);
            let right = n.map_or(Right::Spin, |n| Right::Text(n.to_string()));
            if Self::mod_view_row(ui, t, Some((key, paths)), name, right, n.is_some_and(|n| n > 0), i == 0, false, None).clicked() {
                *search = Some(i as u8);
            }
        }
        let folded = match &v.audit {
            Some(Ok(log)) => Some(Ok(fold_audit(log["audit_log_entries"].as_array().map(Vec::as_slice).unwrap_or(&[])).len())),
            Some(Err(_)) => Some(Err(())),
            None => None,
        };
        let right = match folded {
            None => Right::Spin,
            Some(Ok(n)) => Right::Text(n.to_string()),
            Some(Err(())) => Right::Error(tr("This is Awkward").to_string()),
        };
        if Self::mod_view_row(ui, t, Some(("shield-user", SHIELD_USER)), "Audit Log", right, folded.is_some_and(|f| f.is_ok_and(|n| n > 0)), false, true, None).clicked() {
            *nav = Some(ModPanel::AuditLog);
        }
        ui.add_space(20.0);

        if member.is_some() || self.store.members.contains_key(&(g, user.id)) {
            self.mod_view_mod_perms(ui, t, g, user.id, nav);
            ui.add_space(20.0);
            self.mod_view_role_row(ui, t, g, user.id);
            ui.add_space(20.0);
        }
        self.mod_view_account(ui, t, g, user, member);
    }

    /// "Mod Permissions": the moderator permissions they hold as chips
    /// (a shield on the elevated ones), and "All (N)" to see every one.
    fn mod_view_mod_perms(&self, ui: &mut Ui, t: &Theme, g: Id, u: Id, nav: &mut Option<ModPanel>) {
        let held = self.mod_view_perms(g, u);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, tr("Mod Permissions"), medium(16.0), t.header_primary);
        let all = trf("All ({count})", &[("count", &(held & ALL_PERMS).count_ones())]);
        let g_all = ui.painter().layout_no_wrap(all.to_string(), medium(14.0), t.text_normal);
        let link = Rect::from_min_max(pos2(r.right() - g_all.size().x - 18.0, r.top()), r.max);
        let resp = ui.interact(link, egui::Id::new("mod_view_all_perms"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let color = if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
        ui.painter().galley(pos2(link.left(), r.center().y - g_all.size().y / 2.0), g_all, color);
        svg(ui, "chevron-small", 24, CHEVRON_SMALL_RIGHT, Rect::from_min_size(pos2(r.right() - 16.0, r.center().y - 8.0), vec2(16.0, 16.0)), color);
        if resp.clicked() {
            *nav = Some(ModPanel::Permissions);
        }
        ui.add_space(8.0);

        // The chips, in the role editor's order, wrapped.
        let chips: Vec<(&str, bool)> = PERM_GROUPS.iter().flat_map(|(_, defs)| defs.iter()).filter(|d| d.bit & MOD_PERMS != 0 && held & d.bit != 0).map(|d| (tr(d.name), d.bit & ELEVATED != 0)).collect();
        let w = ui.available_width();
        let inner_w = w - 24.0;
        let mut lines = 1;
        let mut x = 0.0;
        let widths: Vec<f32> = chips.iter().map(|(name, elevated)| ui.painter().layout_no_wrap(name.to_string(), medium(12.0), t.text_normal).size().x + 8.0 + if *elevated { 20.0 } else { 0.0 }).collect();
        for cw in &widths {
            if x > 0.0 && x + cw > inner_w {
                lines += 1;
                x = 0.0;
            }
            x += cw + 8.0;
        }
        let h = if chips.is_empty() { 42.0 } else { 24.0 + lines as f32 * 24.0 + (lines - 1) as f32 * 8.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        ui.painter().rect_filled(rect, 8.0, t.bg_tertiary);
        if chips.is_empty() {
            ui.painter().text(pos2(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, tr("No Mod Permissions"), FontId::proportional(14.0), POSITIVE);
            return;
        }
        let (mut x, mut y) = (rect.left() + 12.0, rect.top() + 12.0);
        for ((name, elevated), cw) in chips.iter().zip(widths) {
            if x > rect.left() + 12.0 && x + cw > rect.right() - 12.0 {
                x = rect.left() + 12.0;
                y += 32.0;
            }
            let chip = Rect::from_min_size(pos2(x, y), vec2(cw, 24.0));
            ui.painter().rect_filled(chip, 4.0, overlay(if *elevated { 0.2 } else { 0.12 }));
            let mut tx = chip.left() + 4.0;
            if *elevated {
                svg(ui, "shield-lock", 24, SHIELD_LOCK, Rect::from_min_size(pos2(tx, chip.top() + 4.0), vec2(16.0, 16.0)), t.text_link);
                tx += 20.0;
            }
            ui.painter().text(pos2(tx, chip.center().y), Align2::LEFT_CENTER, *name, medium(12.0), t.text_normal);
            x += cw + 8.0;
        }
    }

    /// "Roles": their roles as chips (the highest first), and + to give or
    /// take roles when you may.
    fn mod_view_role_row(&self, ui: &mut Ui, t: &Theme, g: Id, u: Id) {
        Self::mod_view_label(ui, t, "Roles");
        let roles = self.mod_view_roles(g, u);
        let can_manage = self.store.has_perm(g, permissions::MANAGE_ROLES);
        let w = ui.available_width();
        // Lay the chips out first, to know how tall the row is.
        let widths: Vec<f32> = roles.iter().map(|r| ui.painter().layout_no_wrap(r.name.clone(), medium(12.0), t.header_primary).size().x + 26.0).collect();
        let mut slots: Vec<(f32, f32)> = Vec::new();
        let (mut x, mut y) = (0.0_f32, 0.0_f32);
        for cw in widths.iter().copied().chain(can_manage.then_some(22.0)) {
            if x > 0.0 && x + cw > w - 24.0 {
                x = 0.0;
                y += 26.0;
            }
            slots.push((x, y));
            x += cw + 4.0;
        }
        let h = if roles.is_empty() && !can_manage { 42.0 } else { y + 22.0 + 24.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        ui.painter().rect_filled(rect, 8.0, t.bg_tertiary);
        if roles.is_empty() && !can_manage {
            ui.painter().text(pos2(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, tr("No Roles"), FontId::proportional(14.0), t.text_normal);
            return;
        }
        let origin = rect.min + vec2(12.0, 12.0);
        for (i, r) in roles.iter().enumerate() {
            let pill = role_pill(ui, t, origin + vec2(slots[i].0, slots[i].1), &r.name, r.color);
            if i == 0 {
                ui.interact(pill, egui::Id::new(("mod_view_top_role", r.id.0)), Sense::hover()).on_hover_text(tr("Highest Role"));
            }
        }
        if can_manage {
            let (sx, sy) = slots[roles.len()];
            let plus = Rect::from_min_size(origin + vec2(sx, sy + 1.0), vec2(20.0, 20.0));
            let resp = ui.interact(plus, egui::Id::new("mod_view_add_role"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr("Add Role"));
            svg(ui, "circle-plus", 24, CIRCLE_PLUS, plus, if resp.hovered() { t.interactive_hover } else { t.interactive_normal });
            let popup = egui::Id::new("mod_view_roles_popup");
            if resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            if ui.memory(|m| m.is_popup_open(popup)) {
                self.mod_view_role_picker(ui, t, g, u, plus, popup);
            }
        }
    }

    /// The + button's list: every role, ticked when they have it; the ones
    /// you can't hand out greyed (the member menu's Roles submenu).
    fn mod_view_role_picker(&self, ui: &Ui, t: &Theme, g: Id, u: Id, anchor: Rect, popup: egui::Id) {
        let Some(gs) = self.store.guilds.get(&g) else { return };
        let mine = self.store.members.get(&(g, u)).map(|m| m.roles.clone()).unwrap_or_default();
        let mut roles: Vec<_> = gs.guild.roles.iter().filter(|r| r.id != g).collect();
        roles.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
        let mut pick: Option<(Id, bool)> = None;
        let area = egui::Area::new(popup.with("area")).order(Order::Foreground).fixed_pos(anchor.left_bottom() + vec2(0.0, 4.0)).constrain(true).show(ui.ctx(), |ui| {
            crate::ui::ctx_menu_frame(t).show(ui, |ui| {
                ui.set_width(200.0);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for r in &roles {
                        let on = mine.contains(&r.id);
                        let dot = if r.color == 0 { None } else { Some(Color32::from_rgb((r.color >> 16) as u8, (r.color >> 8) as u8, r.color as u8)) };
                        if crate::ui::moderation::check_row(ui, t, dot, &r.name, on, self.mod_can_give(g, r)).clicked() {
                            pick = Some((r.id, !on));
                        }
                    }
                });
            });
        });
        ui.ctx().move_to_top(area.response.layer_id);
        // Click elsewhere: closed.
        if ui.input(|i| i.pointer.any_pressed()) && !area.response.rect.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default())) && !anchor.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default())) {
            ui.memory_mut(|m| m.close_popup());
        }
        if let Some((role, add)) = pick {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("mod_view_role_pick"), (g.0, u.0, role.0, add)));
        }
    }

    /// "Account": verification, rules, account and server join dates, how
    /// they joined.
    fn mod_view_account(&self, ui: &mut Ui, t: &Theme, g: Id, user: &User, member: Option<&Value>) {
        Self::mod_view_label(ui, t, "Account");
        let Some(gs) = self.store.guilds.get(&g) else { return };
        let flags = member.and_then(|m| m["flags"].as_u64()).unwrap_or(0);
        const COMPLETED_ONBOARDING: u64 = 1 << 1;
        const BYPASSES_VERIFICATION: u64 = 1 << 2;
        let joined = member.and_then(|m| crate::ui::moderation::unix_of(&m["joined_at"]));
        if member.is_some() {
            // (Discord: verified email or phone, or let in already: a join date.)
            let passed = joined.is_some() || flags & BYPASSES_VERIFICATION != 0;
            Self::mod_view_row(ui, t, Some(("shield-user", SHIELD_USER)), "Passed Verification Level", Right::Pass(passed), false, true, false, None);
            let gated = gs.guild.features.as_ref().is_some_and(|f| f.iter().any(|f| f == "MEMBER_VERIFICATION_GATE_ENABLED"));
            if gated {
                let agreed = flags & (BYPASSES_VERIFICATION | COMPLETED_ONBOARDING) != 0 || member.is_some_and(|m| m["pending"] == json!(false));
                Self::mod_view_row(ui, t, Some(("book-check", BOOK_CHECK)), "Agreed to Rules", Right::Pass(agreed), false, false, false, None);
            }
        }
        let created = (user.id.timestamp_ms() / 1000) as i64;
        Self::mod_view_row(ui, t, Some(("clyde", CLYDE)), "Discord Join Date", Right::Text(short_date(created)), false, member.is_none(), member.is_none(), None);
        if member.is_none() {
            return;
        }
        // Server Join Date, with the server's icon.
        let top = ui.cursor().top();
        Self::mod_view_row(ui, t, None, "", Right::Text(joined.map(short_date).unwrap_or_default()), false, false, false, None);
        let icon = Rect::from_min_size(pos2(ui.max_rect().left() + 12.0, top + 13.0), vec2(16.0, 16.0));
        crate::ui::paint_avatar(ui, icon, gs.guild.icon_url(32), &gs.guild.name);
        ui.painter().text(pos2(icon.right() + 8.0, icon.center().y), Align2::LEFT_CENTER, tr("Server Join Date"), bold_font(14.0), t.header_primary);

        // Join Method: the invite code (or how), and who invited them.
        let join = self.moderation.view.as_ref().and_then(|v| v.join.clone()).unwrap_or(Value::Null);
        let (what, _) = super::members_page::join_method(&join);
        let kind = join["join_source_type"].as_u64().unwrap_or(0);
        let inviter = Id::from_value(&join["inviter_id"]).map(|id| self.store.users.get(&id).map_or_else(|| id.to_string(), |u| self.store.name_in(Some(g), None, u)));
        let footer = inviter.map(|name| format!("{} @{name}", tr(if kind == 1 { "Added by Bot" } else { "Invited by" })));
        let label = if kind == 0 { tr("Unknown").to_string() } else { tr(what).to_string() };
        let resp = Self::mod_view_row(ui, t, Some(("group-plus", GROUP_PLUS)), "Join Method", Right::Text(label), false, false, true, footer.as_deref());
        if kind == 0 {
            resp.on_hover_text(tr("Join method not available"));
        }
    }

    /// Every permission they hold, the roles that grant it, and a search box.
    fn mod_view_permissions(&mut self, ui: &mut Ui, t: &Theme, g: Id, user: &User) {
        Self::mod_view_label(ui, t, "All Granted Permissions");
        let member = self.store.members.contains_key(&(g, user.id)) && !self.moderation.view.as_ref().is_some_and(|v| v.gone);
        if !member {
            ui.label(egui::RichText::new(tr("User is no longer a member of this server.")).size(14.0).color(t.text_muted));
            return;
        }
        let Some(v) = self.moderation.view.as_mut() else { return };
        let mut query = std::mem::take(&mut v.perm_search);
        let w = ui.available_width();
        input(ui, t, egui::Id::new("mod_view_perm_search"), &mut query, "Search permission names, category, or description...", 1, 100, w);
        ui.add_space(12.0);
        let needle = query.trim().to_lowercase();
        if let Some(v) = self.moderation.view.as_mut() {
            v.perm_search = query;
        }
        let Some(gs) = self.store.guilds.get(&g) else { return };
        let owner = gs.guild.owner_id == Some(user.id);
        let held = self.mod_view_perms(g, user.id);
        let ids = self.store.members.get(&(g, user.id)).map(|m| m.roles.clone()).unwrap_or_default();
        let mut sorted: Vec<_> = gs.guild.roles.iter().filter(|r| r.id == g || ids.contains(&r.id)).collect();
        sorted.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
        let can_roles = self.store.has_perm(g, permissions::MANAGE_ROLES);
        let mut open_role: Option<Id> = None;
        let mut shown = 0;
        for (group, defs) in PERM_GROUPS {
            for d in defs.iter().filter(|d| held & d.bit != 0) {
                let elevated = d.bit & ELEVATED != 0;
                let tagline = if elevated { Some(tr("Elevated")) } else if d.bit & MOD_PERMS != 0 { Some(tr("Moderator")) } else { None };
                if !needle.is_empty() {
                    let hit = |s: &str| s.to_lowercase().contains(&needle);
                    if !hit(tr(d.name)) && !hit(tr(d.desc)) && !hit(tr(group)) && !tagline.is_some_and(hit) {
                        continue;
                    }
                }
                shown += 1;
                let granting: Vec<_> = sorted.iter().filter(|r| r.permission_bits() & (d.bit | permissions::ADMINISTRATOR) != 0).collect();
                let count = granting.len() + usize::from(owner);
                egui::Frame::none().fill(t.bg_tertiary).rounding(8.0).inner_margin(12.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
                    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
                    ui.painter().text(pos2(head.left(), head.top() + 9.0), Align2::LEFT_CENTER, tr(d.name), medium(16.0), t.header_primary);
                    let cat = ui.painter().text(pos2(head.left(), head.top() + 28.0), Align2::LEFT_CENTER, tr(group), FontId::proportional(12.0), t.text_muted);
                    if let Some(tag) = tagline {
                        ui.painter().circle_filled(pos2(cat.right() + 6.0, cat.center().y), 2.0, t.text_muted);
                        let mut x = cat.right() + 12.0;
                        let color = if elevated { t.text_link } else { t.text_muted };
                        if elevated {
                            svg(ui, "shield-lock", 24, SHIELD_LOCK, Rect::from_min_size(pos2(x, cat.center().y - 6.0), vec2(12.0, 12.0)), t.text_link);
                            x += 16.0;
                        }
                        let tr_rect = ui.painter().text(pos2(x, cat.center().y), Align2::LEFT_CENTER, tag, FontId::proportional(12.0), color);
                        if elevated {
                            let hover = Rect::from_min_max(pos2(cat.right() + 12.0, tr_rect.top()), tr_rect.max);
                            ui.interact(hover, egui::Id::new(("mod_view_elevated", d.bit)), Sense::hover())
                                .on_hover_text(tr("Elevated permissions grant higher levels of access to server settings, and should only be granted to highly trusted mods."));
                        }
                    }
                    ui.painter().text(pos2(head.right(), head.top() + 9.0), Align2::RIGHT_CENTER, count.to_string(), medium(14.0), t.text_normal);
                    ui.label(egui::RichText::new(tr(d.desc)).size(14.0).color(t.text_muted));
                    ui.add_space(4.0);
                    // The roles granting it, as chips (clickable to edit when you manage roles).
                    let avail = ui.available_width();
                    let names: Vec<(Option<Id>, String, u32)> = owner.then(|| (None, tr("Server Owner").to_string(), 0)).into_iter().chain(granting.iter().map(|r| (Some(r.id), if r.id == g { "@everyone".to_string() } else { r.name.clone() }, r.color))).collect();
                    let widths: Vec<f32> = names.iter().map(|(_, n, _)| ui.painter().layout_no_wrap(n.clone(), medium(12.0), t.header_primary).size().x + 26.0).collect();
                    let mut rows = 1;
                    let mut x = 0.0;
                    for cw in &widths {
                        if x > 0.0 && x + cw > avail {
                            rows += 1;
                            x = 0.0;
                        }
                        x += cw + 4.0;
                    }
                    let (area, _) = ui.allocate_exact_size(vec2(avail, rows as f32 * 26.0 - 4.0), Sense::hover());
                    let (mut x, mut y) = (area.left(), area.top());
                    for ((role, name, color), cw) in names.iter().zip(widths) {
                        if x > area.left() && x + cw > area.right() {
                            x = area.left();
                            y += 26.0;
                        }
                        let pill = role_pill(ui, t, pos2(x, y), name, *color);
                        if let Some(role) = role.filter(|_| can_roles) {
                            let r = ui.interact(pill, egui::Id::new(("mod_view_grant", d.bit, role.0)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                            if r.hovered() {
                                ui.painter().rect_stroke(pill, 4.0, Stroke::new(1.0_f32, t.interactive_normal));
                            }
                            if r.clicked() {
                                open_role = Some(role);
                            }
                        }
                        x += cw + 4.0;
                    }
                });
                ui.add_space(8.0);
            }
        }
        if shown == 0 {
            ui.label(egui::RichText::new(tr("No permissions found")).size(14.0).color(t.text_normal));
        }
        if let Some(role) = open_role {
            self.open_server_role(g, role);
        }
    }

    /// "Moderator Action Log": the audit log entries about them.
    fn mod_view_audit(&self, ui: &mut Ui, t: &Theme, g: Id) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, tr("Moderator Action Log"), medium(14.0), t.text_normal);
        ui.add_space(8.0);
        let Some(v) = self.moderation.view.as_ref() else { return };
        let log = match &v.audit {
            None => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                ui.painter().rect_filled(r, 8.0, t.bg_tertiary);
                egui::Spinner::new().size(20.0).paint_at(ui, Rect::from_center_size(r.center(), vec2(20.0, 20.0)));
                return;
            }
            Some(Err(_)) => {
                egui::Frame::none().fill(t.bg_tertiary).rounding(8.0).inner_margin(12.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new(tr("This is Awkward")).font(bold_font(14.0)).color(t.text_normal));
                    ui.label(egui::RichText::new(tr("We broke something. Come back later.")).size(14.0).color(t.text_muted));
                });
                return;
            }
            Some(Ok(log)) => log,
        };
        let entries = log["audit_log_entries"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let groups = fold_audit(entries);
        let last = groups.len().saturating_sub(1);
        for (n, i) in groups.into_iter().enumerate() {
            let e = &entries[i];
            let parts = self.audit_sentence(g, log, e);
            let reason = e["reason"].as_str().filter(|r| !r.is_empty());
            let date = Id::from_value(&e["id"]).and_then(|id| crate::dates::local((id.timestamp_ms() / 1000) as i64)).map(|d| crate::dates::format(&d, crate::dates::Format::Date)).unwrap_or_default();
            let rounding = Rounding { nw: if n == 0 { 8.0 } else { 0.0 }, ne: if n == 0 { 8.0 } else { 0.0 }, sw: if n == last { 8.0 } else { 0.0 }, se: if n == last { 8.0 } else { 0.0 } };
            egui::Frame::none().fill(t.bg_tertiary).rounding(rounding).inner_margin(12.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let w = ui.available_width();
                let date_g = ui.painter().layout_no_wrap(date.clone(), medium(14.0), t.header_primary);
                let mut job = egui::text::LayoutJob::default();
                for (text, strong) in &parts {
                    let (font, color) = if *strong { (bold_font(14.0), t.header_primary) } else { (FontId::proportional(14.0), t.text_normal) };
                    job.append(text, 0.0, egui::TextFormat { font_id: font, color, ..Default::default() });
                }
                job.wrap.max_width = w - date_g.size().x - 12.0;
                let galley = ui.painter().layout_job(job);
                let (row, _) = ui.allocate_exact_size(vec2(w, galley.size().y.max(18.0)), Sense::hover());
                ui.painter().galley(row.min, galley, t.text_normal);
                ui.painter().galley(pos2(row.right() - date_g.size().x, row.top()), date_g, t.header_primary);
                if let Some(reason) = reason {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(reason).size(14.0).color(t.text_muted));
                }
            });
            if n != last {
                ui.add_space(1.0);
            }
        }
    }

    /// Server Activity's rows: the messages, links or media they sent here,
    /// in the search results (Discord's message history page).
    fn mod_view_search(&mut self, g: Id, user: &User, which: u8) {
        let Some(ch) = self.current_channel else { return };
        let mut filters = SearchQuery { author_id: vec![user.id], ..Default::default() };
        let mut text = format!("from:{}", user.username);
        match which {
            1 => {
                filters.has = vec!["link".into()];
                text.push_str(" has:link");
            }
            2 => {
                filters.attachment_extension = MEDIA_EXTENSIONS.iter().map(|e| e.to_string()).collect();
                text.push_str(" has:file");
            }
            _ => {}
        }
        // From the Members page: back to the chat, where the results show.
        self.guild_pages.open = None;
        self.search_input = text.clone();
        self.run_search(Some(g), ch, false, text, filters);
    }

    /// A role picked in the + list (taken after drawing).
    fn mod_view_take_role_pick(&mut self) {
        let key = egui::Id::new("mod_view_role_pick");
        if let Some((g, u, role, add)) = self.ctx.data_mut(|d| d.remove_temp::<(u64, u64, u64, bool)>(key)) {
            self.mod_set_role(Id(g), Id(u), Id(role), add);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, kind: u64, target: &str, user: &str) -> Value {
        json!({ "id": id.to_string(), "action_type": kind, "target_id": target, "user_id": user })
    }

    /// A snowflake `secs` seconds after Discord's epoch.
    fn at(secs: u64) -> u64 {
        (secs * 1000) << 22
    }

    #[test]
    fn audit_entries_fold_like_discords() {
        // Newest first: two role updates a minute apart fold; one an hour
        // later doesn't; message deletes never fold.
        let list = vec![
            entry(at(10_000), 72, "5", "1"),
            entry(at(9_000), 72, "5", "1"),
            entry(at(7_260), 25, "5", "1"),
            entry(at(3_660), 25, "5", "1"),
            entry(at(3_600), 25, "5", "1"),
        ];
        assert_eq!(fold_audit(&list), vec![0, 1, 2, 4]);
        assert_eq!(fold_audit(&[]), Vec::<usize>::new());
    }

    #[test]
    fn the_counts_ask_one_search_with_three_tabs() {
        let b = counts_body(Id(7));
        assert_eq!(b["tabs"]["messages"], json!({ "author_id": ["7"], "limit": 1, "cursor": null }));
        assert_eq!(b["tabs"]["links"]["has"], json!(["link"]));
        assert_eq!(b["tabs"]["media"]["attachment_extension"].as_array().map(Vec::len), Some(12));
        assert_eq!(b["track_exact_total_hits"], json!(true));
    }

    #[test]
    fn a_timeout_counts_down_in_units() {
        assert_eq!(countdown(90_061), "1d 1h 1m 1s");
        assert_eq!(countdown(59), "59s");
        assert_eq!(countdown(3600), "1h 0m 0s");
    }

    #[test]
    fn every_permission_is_counted_once() {
        assert_eq!(ALL_PERMS.count_ones(), 53);
        assert_eq!(MOD_PERMS.count_ones(), 15);
        assert_eq!(ELEVATED & !MOD_PERMS, 0);
    }
}

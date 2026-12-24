//! Home → Nitro Home for Nitro subscribers: Discord web's subscriber home,
//! drawn natively. "GOOD EVENING," over your avatar and styled name, Explore
//! What's New, Nitro Rewards (the partner offers), Check Out These Nitro
//! Favorites by Discord's tabs, and Gift Nitro.
//!
//! Which cards show is decided as Discord web decides it: by your Nitro
//! tenure (your profile's `premium_since`), by the Orbs the Nitro program
//! gives you each month (`GET /users/@me/program-rewards`, which web asks
//! for at startup and RustCord the first time the page opens), and by the
//! experiments READY put your account in (`crate::apex`). Until your profile
//! and the rewards are in, the page is a spinner, as on web.
//!
//! Left out: offers that come from Discord's promotions feed (Voicemod, Call
//! of Duty), which RustCord doesn't load, the referral card, the wishlist and
//! the Orb drop countdown. Claiming a partner reward, and everything Discord
//! opens in a dialog of its own, happens on discord.com. Discord animates the
//! hero; RustCord shows its still, so the page costs nothing while you read.
//!
//! The pictures are Discord's own files, let go of once the page is left.

use super::motion;
use super::nitro_home::{button, cover, ginto, glyph, picture, picture_tall, text, Look, BOLT, HERO_WUMPUS, KEY, ORB, STAR};
use crate::app::{RustCord, SettingsTab};
use crate::features::StorePage;
use crate::i18n::{tr, trf};
use crate::style::{bold_font, icon, icon_font, medium, Theme};
use chrono::{DateTime, Datelike, Local, Months, TimeZone};
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align2, Color32, FontId, Id, Mesh, Pos2, Rect, ScrollArea, Sense, Stroke, TextFormat, Ui, UiBuilder};
use serde_json::Value;

/// The Orbs the Nitro program gives (the tag it's kept under in `api_results`).
const PROGRAM_REWARDS: (&str, &str) = ("us:program-rewards", "/users/@me/program-rewards");
/// The Nitro program among them (Discord's `RewardProgram.NITRO`).
const NITRO_PROGRAM: u64 = 0;

// The experiments the page reads, by Discord's names.
const ORB_DROPS_ENDING: &str = "2026-11-norbs";
const ORB_DROPS_ENDED: &str = "2026-11-norbs-2";
const QUEST_ORB_MULTIPLIER: &str = "2026-04-quests-premium-orb-multiplier-marketing";
const UPLOADS_1GB: &str = "2026-09-nitro-file-upload-rollout";
const VICE_CITY: &str = "2026-09-hexagon-campaign-client";
const YOUTUBE: &str = "2026-09-youtube-3p";
const XBOX: &str = "2026-03-croissant";
const LOGITECH: &str = "2026-03-l-3pp";
const STEELSERIES: &str = "2026-03-steelseries-3p-recurring";

/// The last monthly Orb drop (Discord's `NORBS_END_DATE`).
const ORB_DROPS_END: (i32, u32, u32) = (2026, 12, 21);
/// Nitro members can pick the Vice City theme, font and icon through
/// February 20 (Discord's campaign page); the card goes with them.
const VICE_CITY_END: (i32, u32, u32) = (2027, 2, 21);

const CDN: &str = "https://cdn.discordapp.com/assets/content/";

/// Discord's dark card colours, for light themes (the cards stay dark there).
const DARK_CARD: Color32 = Color32::from_rgb(36, 36, 41);
const DARK_RING: Color32 = Color32::from_rgba_premultiplied(9, 9, 9, 18);
const DARK_TITLE: Color32 = Color32::from_rgb(251, 251, 251);
const DARK_TEXT: Color32 = Color32::from_rgb(239, 239, 241);
const DARK_MUTED: Color32 = Color32::from_rgb(150, 151, 158);
/// The pill's words.
const PILL_TEXT: Color32 = Color32::from_rgb(47, 48, 53);
/// A progress bar's track, and the blue it fills with.
const TRACK: Color32 = Color32::from_rgba_premultiplied(24, 24, 26, 41);
const PROGRESS: (Color32, Color32) = (Color32::from_rgb(88, 101, 242), Color32::from_rgb(157, 167, 255));
/// The favourites' tabs, and the one picked.
const TAB: Color32 = Color32::from_rgba_premultiplied(18, 18, 19, 31);
const TAB_HOVER: Color32 = Color32::from_rgba_premultiplied(24, 24, 26, 41);
const BLURPLE: Color32 = Color32::from_rgb(88, 101, 242);
/// The carousel's arrows and the bars' buttons: dark glass, hairline edge.
const GLASS_DARK: Color32 = Color32::from_black_alpha(143);
const GLASS_EDGE: Color32 = Color32::from_rgba_premultiplied(6, 6, 6, 10);

/// Discord's layout (px from the page's top, at its 1200 px column).
const NAV_H: f32 = 48.0;
const COLUMN: f32 = 1200.0;
const GREETING_TOP: f32 = 129.0;
const NAME_ROW: f32 = 67.0;
const EXPLORE_TOP: f32 = 306.0;
const CARD_H: f32 = 380.0;
const GAP: f32 = 24.0;
/// From a section's last cards to the next heading.
const SECTION_GAP: f32 = 88.0;
const HEADING_TO_CARDS: f32 = 50.0;
const FAV_W: f32 = 280.0;
const FAV_STEP: f32 = 316.0;
const GIFT_H: f32 = 454.0;
/// Discord's purple gradient across the top of the page, 984 px tall.
const BACKDROP: &str = "https://discord.com/assets/3ebfa123a3805f56.svg";
const BACKDROP_H: f32 = 984.0;
const GIFT_ART: &str = "https://cdn.discordapp.com/assets/content/577cd1f06ad2e0559c8a531a20a840448c66d6a6251f5c0bac311ceba4d37396.png";
const FOOTER: &str = "https://discord.com/assets/cd2be35d285d4675.svg";
const GIFT_URL: &str = "https://discord.com/store";

/// Nitro's tenure tiers: months, badge, its picture on the Reward card, and
/// its plain badge (none for a first month).
struct Tier {
    months: u32,
    name: &'static str,
    art: &'static str,
    badge: Option<&'static str>,
}

const TIERS: [Tier; 8] = [
    Tier { months: 1, name: "Nitro Bronze", art: "d8df65e0c94fd9d1f5028b4b252710fede2f4059d419d32b6f70f253f0c27999.png", badge: None },
    Tier { months: 3, name: "Nitro Silver", art: "d0e033cda164abbfc02c39e70afcccb410954ceb63544178608eff0323092ccd.png", badge: Some("a28ccbd2a55e8413") },
    Tier { months: 6, name: "Nitro Gold", art: "a67846bf44a97eeaf00209a31f30146f2c3685abb207ec89f1aa97404efb7883.png", badge: Some("45bb84c5fd852085") },
    Tier { months: 12, name: "Nitro Platinum", art: "10b3c17fdd7d4f454e9c2335a94e48f05a1ed9c23e5f48101e5b9895f8055bb7.png", badge: Some("d343a0b3439e81d1") },
    Tier { months: 24, name: "Nitro Diamond", art: "1468c2db0e265bed25bdcae7f6fe586a66493cd7c8cf0ca9228dc8b899e22d1b.png", badge: Some("bb018f1613e8d528") },
    Tier { months: 36, name: "Nitro Emerald", art: "5d4f18789f059f49d6bb2519692c96e36479ddac46af90030e6bb0473199f0ed.png", badge: Some("11a893d07ab86fe4") },
    Tier { months: 60, name: "Nitro Ruby", art: "ecfc2da5e1ee0563dc487d35e1aad74f083dd2f18e5798028ffbc96f255d6840.png", badge: Some("2801bd9ef48c1d87") },
    Tier { months: 72, name: "Nitro Opal", art: "7fbfa17e5011425252d9ff6c1f286f41560c8acc58cb543b3c895031ffda5289.png", badge: Some("c20bd44dcc3b5ecb") },
];

impl Tier {
    fn art(&self) -> String {
        format!("{CDN}{}", self.art)
    }

    fn badge(&self) -> String {
        self.badge.map_or_else(|| self.art(), |b| format!("https://discord.com/assets/{b}.svg"))
    }
}

/// Where you are in Nitro's tenure: your tier, since when, the card's line
/// and how far to the next tier.
struct Tenure {
    tier: &'static Tier,
    since: DateTime<Local>,
    line: String,
    progress: f32,
}

/// Discord's tenure card (`useTenureRewardCard`), from `premium_since`.
fn tenure(since: DateTime<Local>, now: DateTime<Local>) -> Option<Tenure> {
    let months = whole_months(since, now);
    let i = TIERS.iter().rposition(|t| t.months <= months)?;
    let tier = &TIERS[i];
    let next = TIERS.get(i + 1);
    let next_at = next.and_then(|n| since.checked_add_months(Months::new(n.months)));
    let line = match (next, next_at) {
        (Some(n), Some(at)) if (at - now).num_hours() <= 30 * 24 => {
            let days = ((at - now).num_hours() + 23).div_euclid(24).max(1);
            if days == 1 {
                trf("1 day to {nextBadgeName}", &[("nextBadgeName", &n.name)])
            } else {
                trf("{days} days to {nextBadgeName}", &[("days", &days), ("nextBadgeName", &n.name)])
            }
        }
        (Some(n), Some(at)) if now.checked_add_months(Months::new(3)).is_some_and(|limit| at <= limit) => {
            // (Months left, a part of one counting as one.)
            let whole = whole_months(now, at);
            let left = if now.checked_add_months(Months::new(whole)).is_some_and(|m| m < at) { whole + 1 } else { whole };
            trf("{months} months to {nextBadgeName}", &[("months", &left), ("nextBadgeName", &n.name)])
        }
        _ => length(tier.months),
    };
    // (Discord counts from the day after you subscribed.)
    let progress = match next_at {
        Some(at) => ((now - since - chrono::Duration::days(1)).num_seconds() as f32 / (at - since).num_seconds().max(1) as f32).clamp(0.0, 1.0),
        None => 1.0,
    };
    Some(Tenure { tier, since, line, progress })
}

/// "3 Months", "1 Year": a tier's length.
fn length(months: u32) -> String {
    match months {
        1 => tr("1 Month").to_owned(),
        m if m < 12 => trf("{n} Months", &[("n", &m)]),
        12 => tr("1 Year").to_owned(),
        m => trf("{n} Years", &[("n", &(m / 12))]),
    }
}

/// Calendar months from `from` to `to`, counting only whole ones.
fn whole_months(from: DateTime<Local>, to: DateTime<Local>) -> u32 {
    let guess = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32;
    let guess = guess.max(0) as u32;
    if from.checked_add_months(Months::new(guess)).is_some_and(|d| d > to) {
        guess.saturating_sub(1)
    } else {
        guess
    }
}

/// The Orbs the Nitro program gives each month, from `GET
/// /users/@me/program-rewards` (a list of rewards by program; taken wrapped
/// in an object too).
fn nitro_orbs(v: &Value) -> Option<u64> {
    let program = |r: &Value| r["reward_program"].as_u64().or_else(|| r["reward_program"].as_str()?.parse().ok());
    let rewards: Vec<&Value> = match v {
        Value::Array(list) => list.iter().collect(),
        Value::Object(o) if o.contains_key("reward_program") => vec![v],
        Value::Object(o) => o.values().filter_map(Value::as_array).flatten().collect(),
        _ => Vec::new(),
    };
    rewards.into_iter().find(|r| program(r) == Some(NITRO_PROGRAM))?["reward_amount"].as_u64().filter(|n| *n > 0)
}

fn local_date((y, m, d): (i32, u32, u32)) -> Option<DateTime<Local>> {
    Local.with_ymd_and_hms(y, m, d, 0, 0, 0).earliest()
}

/// What a click on the page asks for.
#[derive(Clone)]
enum Go {
    Settings(SettingsTab),
    Page(StorePage),
    /// Your own profile (your badges).
    Profile,
    /// A partner offer, on discord.com's Nitro Home (`?perk=` scrolls to it).
    Perk(&'static str),
    Gift,
}

/// What stands over a card's title.
enum Caption {
    Text(String),
    /// A partner's logo: its picture and width, 20 px tall.
    Logo(&'static str, f32),
}

/// A card's picture.
enum Art {
    /// In the card's upper part, as wide as Discord draws it at most.
    Picture(String, f32),
    /// Behind the whole card, under a veil of the partner's colour.
    Cover(&'static str, Color32),
}

/// One of Discord's perk cards (`PerkDiscoverabilityCard`).
struct Card {
    id: &'static str,
    pill: Option<String>,
    caption: Option<Caption>,
    title: String,
    text: String,
    art: Art,
    progress: Option<f32>,
    cta: Option<(String, Go)>,
}

impl Card {
    fn new(id: &'static str, title: &str, text: String, art: Art) -> Self {
        Self { id, pill: None, caption: None, title: tr(title).to_owned(), text, art, progress: None, cta: None }
    }

    fn cta(mut self, label: &str, go: Go) -> Self {
        self.cta = Some((tr(label).to_owned(), go));
        self
    }

    fn take_me_there(self, go: Go) -> Self {
        self.cta("Take me there", go)
    }
}

fn content(file: &str, w: f32) -> Art {
    Art::Picture(format!("{CDN}{file}"), w)
}

/// The favourites' tabs, by Discord's names.
const TABS: [&str; 4] = ["Best of Nitro", "Appearance & Style", "Discord Upgrades", "VIP Extras"];
const BEST: u8 = 1;
const STYLE: u8 = 2;
const UPGRADES: u8 = 4;
const VIP: u8 = 8;

/// The perks the page shows that aren't decided by anything (Discord's
/// `NITRO_PERK_CARDS` and its favourites): id, title, line, tabs, picture
/// (file, width) and where Take me there goes.
struct Perk {
    id: &'static str,
    title: &'static str,
    text: &'static str,
    tabs: u8,
    art: (&'static str, f32),
    go: Option<Go>,
}

const PERMADECOS: Perk = Perk {
    id: "permadecos",
    title: "Lasting Quest rewards",
    text: "Hold onto many of the Avatar Decorations you’ve earned from Quests longer.",
    tabs: VIP,
    art: ("ef081d5f86c6c1d63f7f026517c0226c59bba2618b3d65a7ce91dc10019b35ad.svg", 288.0),
    go: Some(Go::Settings(SettingsTab::Profiles)),
};
const DISPLAY_NAME_STYLES: Perk = Perk {
    id: "displayNameStyles",
    title: "Display Name Styles",
    text: "Mix and match styles to create an unforgettable display name.",
    tabs: STYLE,
    art: ("cd580e29aa6ad4aa731dba64c23331d6bc556ad2e236ec1b5781206f6e71cb50.svg", 288.0),
    go: Some(Go::Settings(SettingsTab::Profiles)),
};
const CLIENT_THEMES: Perk = Perk {
    id: "clientThemes",
    title: "Color Themes",
    text: "Create your perfect theme, or choose from {themeCount}+ themes like Cotton Candy, Midnight Blurple, and more.",
    tabs: BEST | STYLE,
    art: ("c0c412ad58e2520901e2cb967308eb432d0b349b3b5f54b14f141e12b80f7d42.svg", 288.0),
    go: Some(Go::Settings(SettingsTab::Appearance)),
};
const CUSTOM_APP_ICONS: Perk = Perk {
    id: "customAppIcons",
    title: "Custom app icons",
    text: "Choose a mobile and in-app desktop icon that fits your vibe.",
    tabs: STYLE,
    art: ("7bb191dd09571f8910a367c7cf35b500ea7b64dde29309c7c74831cc16b1dc1d.png", 288.0),
    go: Some(Go::Settings(SettingsTab::Appearance)),
};

/// Check Out These Nitro Favorites in Discord's order. The subscriber badge,
/// larger uploads and the Orb cards are made where they're shown.
const FAVORITES: [Perk; 14] = [
    Perk {
        id: "serverBoosts",
        title: "{boostCount} Server Boosts + {percentageOff}% off",
        text: "Support the servers you love with {boostCount} included Boosts and {percentageOff}% off when you buy more.",
        tabs: BEST | UPGRADES,
        art: ("a9ce5551f37c49862694d063777be6e02b9190ff9a205c7c62f5fe9cecb673de.svg", 288.0),
        go: Some(Go::Settings(SettingsTab::ServerBoost)),
    },
    Perk {
        id: "profiles",
        title: "Customize your profile",
        text: "Explore all the ways to personalize your profile including animated avatars, color themes, and per-server profiles.",
        tabs: BEST | STYLE,
        art: ("a89ff8a07704142beff857453a6c8aa15400cf711f8fe3cbbfa7ff4f0b2a334f.svg", 288.0),
        go: Some(Go::Settings(SettingsTab::Profiles)),
    },
    Perk {
        id: "hdVideo",
        title: "HD streaming",
        text: "Share every clutch moment in up to 4K at 60fps.",
        tabs: BEST | UPGRADES,
        art: ("2af3a2846a762c266ce197f82418f1f084b3b7aa12a3f38d4865682a2f715072.svg", 288.0),
        go: None,
    },
    CLIENT_THEMES,
    Perk {
        id: "moreEmojis",
        title: "Custom emojis anywhere",
        text: "Hype, roast, and meme with custom emojis anywhere.",
        tabs: BEST | UPGRADES,
        art: ("96dd57d4bf82369b228168d944da9a2d72bdf1f73640cd50802379ffcf925354.svg", 288.0),
        go: None,
    },
    CUSTOM_APP_ICONS,
    Perk {
        id: "entranceSounds",
        title: "Entrance Sounds",
        text: "Make an entrance with a unique soundboard sound when you join voice channels.",
        tabs: STYLE,
        art: ("61471321446262d980f72210a31bbce561d7021e51f4ea2988d63e413df9fe04.svg", 288.0),
        go: Some(Go::Settings(SettingsTab::VoiceVideo)),
    },
    DISPLAY_NAME_STYLES,
    Perk {
        id: "customSounds",
        title: "Custom sounds everywhere",
        text: "Bring on the chaos with custom soundboard sounds across voice channels.",
        tabs: UPGRADES,
        art: ("2d617cf5c40353ca4ec6ac76e1a48f6781439c18db06b8cfab0f194358abe555.svg", 288.0),
        go: None,
    },
    Perk {
        id: "specialStickers",
        title: "Custom stickers anywhere",
        text: "Drop your favorite stickers wherever you're chatting.",
        tabs: UPGRADES,
        art: ("c561ce5c9866c0bdb3f8c9dc43164f873414c3d905d1ab4beace8020dc4933fc.svg", 216.0),
        go: None,
    },
    Perk {
        id: "superReactions",
        title: "Super Reactions",
        text: "Bring extra hype to the chat with action-packed, animated reactions.",
        tabs: UPGRADES,
        art: ("8a9a80f2b924da025612a160c7dc74c5e0fe675a90e3424737e6c5927739a6d0.svg", 288.0),
        go: None,
    },
    Perk { id: "videoBackgrounds", title: "Video backgrounds", text: "Add some personality to video calls with custom backgrounds.", tabs: UPGRADES, art: ("", 222.0), go: None },
    Perk {
        id: "earlyAccess",
        title: "Early access",
        text: "Get your hands on certain new features before they’re released to everyone else.",
        tabs: VIP,
        art: ("3ba8fce33a4733cdbadc10ac378d1b5523b0c0961e7edc74372c159e3009727f.svg", 288.0),
        go: None,
    },
    Perk {
        id: "memberPricing",
        title: "Special shop pricing",
        text: "Enjoy sweet discounts on any—or every!—item at the Shop.",
        tabs: VIP,
        art: ("1314d17fb23c01337cac4bfdaaff48c5e6ac1f515b0647f0964922b988f095c1.svg", 288.0),
        go: Some(Go::Page(StorePage::Shop)),
    },
];

/// Video backgrounds' picture, by theme (Discord's own files).
const VIDEO_BACKGROUNDS: (&str, &str) = ("https://discord.com/assets/1eb1b74667b4c0f0.svg", "https://discord.com/assets/983b60e4fcaf973b.svg");

impl Perk {
    fn card(&self, light: bool) -> Card {
        let args: [(&str, &dyn std::fmt::Display); 3] = [("boostCount", &2), ("percentageOff", &30), ("themeCount", &20)];
        let art = if self.id == "videoBackgrounds" { Art::Picture((if light { VIDEO_BACKGROUNDS.1 } else { VIDEO_BACKGROUNDS.0 }).to_owned(), self.art.1) } else { content(self.art.0, self.art.1) };
        let mut card = Card::new(self.id, "", trf(self.text, &args), art);
        card.title = trf(self.title, &args);
        match &self.go {
            Some(Go::Page(StorePage::Shop)) => card.cta("Visit the Shop", Go::Page(StorePage::Shop)),
            Some(go) => card.take_me_there(go.clone()),
            None => card,
        }
    }
}

/// Nitro Rewards' wide card: the partner's offer over its picture.
struct Featured {
    id: &'static str,
    background: &'static str,
    tint: Color32,
    logo: (&'static str, f32),
    title: String,
    text: String,
    cta: String,
}

/// Every picture the page may load (to let go of).
fn pictures() -> Vec<String> {
    let fixed = [
        BACKDROP,
        GIFT_ART,
        FOOTER,
        HERO_WUMPUS,
        STAR,
        ORB,
        KEY,
        BOLT,
        VIDEO_BACKGROUNDS.0,
        VIDEO_BACKGROUNDS.1,
        ORB_DROP_ART,
        YOUTUBE_BACKGROUND,
        YOUTUBE_LOGO,
        XBOX_BACKGROUND,
        XBOX_LOGO,
        LOGITECH_BACKGROUND,
        LOGITECH_LOGO,
        STEELSERIES_BACKGROUND,
        STEELSERIES_LOGO,
    ];
    let files = [ORB_MULTIPLIER_ART, VICE_CITY_ART, UPLOADS_ART].into_iter().chain(FAVORITES.iter().chain([&PERMADECOS]).map(|p| p.art.0));
    let mut all: Vec<String> = fixed.into_iter().map(str::to_owned).collect();
    all.extend(files.filter(|f| !f.is_empty()).map(|f| format!("{CDN}{f}")));
    all.extend(TIERS.iter().flat_map(|t| [t.art(), t.badge()]));
    all
}

const ORB_DROP_ART: &str = "https://discord.com/assets/8f530451dce1ccc0.svg";
/// (1152 × 648 as Discord serves it, drawn 280 wide.)
const ORB_MULTIPLIER_ART: &str = "6a45cf480a4894d29a155fbc23df4dca701a69e7f09227ef964a61bdb6e5833a.png#fit=560x316";
const VICE_CITY_ART: &str = "f7e273b7dc25e6660e31315b01153be32ddbbb5d2934b9021b70aff085d022b2.svg";
const UPLOADS_ART: &str = "804d87fc1c1330e6413159eaacc359de89bdfbec7b4602532b1bd074868783c8.svg";
/// (4560 × 1520 as Discord serves it: kept no bigger than the card needs.)
const YOUTUBE_BACKGROUND: &str = "https://cdn.discordapp.com/assets/content/6936886d1c55035bd3f56b7594d80dd08e7d3e859be8630f3ef667b338a1dd78.webp#fit=1600x534";
const YOUTUBE_LOGO: &str = "https://cdn.discordapp.com/assets/content/1db181f0a98c20928da64ee63fe3184fd6b60f1b7d4c4fb69560aeb802b55c28.svg";
const XBOX_BACKGROUND: &str = "https://cdn.discordapp.com/assets/content/d4df72c6296aa03acfcacf6e63591b9ad917c4a12fa14aa726e6ce65e749a436.png";
const XBOX_LOGO: &str = "https://cdn.discordapp.com/assets/content/faf904a149b90411034912085118d871e8cd3d44110f7a6ad22d84afd7bee524.png";
const LOGITECH_BACKGROUND: &str = "https://cdn.discordapp.com/assets/content/2cc5d80403549735a2556ca7fd31d7b773826f7e46cd2a301aadb2330059d323.svg";
const LOGITECH_LOGO: &str = "https://cdn.discordapp.com/assets/content/bc7282fb45c16d6041f35bf9534fd40d9a9ec5383fd2088793ecc4e916c00f7d.svg";
const STEELSERIES_BACKGROUND: &str = "https://cdn.discordapp.com/assets/content/202c441e48d2930f99f9519c9699fb047af18c4d0ec0cb490480a9a6f9d326ec.webp";
const STEELSERIES_LOGO: &str = "https://discord.com/assets/aae9b13becd816cf.svg";
/// The partners' colours under the words.
const YOUTUBE_TINT: Color32 = Color32::from_rgb(0x3e, 0x00, 0x0c);
const XBOX_TINT: Color32 = Color32::from_rgb(0x05, 0x4b, 0x16);
const GEAR_TINT: Color32 = Color32::from_rgb(0x2e, 0x21, 0x3d);

/// egui memory: the pass the page was last drawn on.
fn shown_id() -> Id {
    Id::new("nitro_subscriber_shown")
}

/// Let go of the page's pictures once it hasn't been drawn for a frame.
/// Called every frame.
pub(crate) fn let_go_unless_shown(ctx: &egui::Context) {
    let Some(pass) = ctx.data(|d| d.get_temp::<u64>(shown_id())) else { return };
    if pass + 1 < ctx.cumulative_pass_nr() {
        ctx.data_mut(|d| d.remove::<u64>(shown_id()));
        for url in pictures() {
            ctx.forget_image(&url);
        }
    }
}

/// The favourites' tab and how far its row is scrolled.
#[derive(Clone, Copy, Default)]
struct Carousel {
    tab: usize,
    offset: f32,
}

impl RustCord {
    /// Whether the subscriber home has what it waits for (asking for it if
    /// not): your profile and the Nitro program's rewards.
    fn nitro_home_ready(&mut self) -> bool {
        let Some(me) = self.store.me_id() else { return false };
        self.want_profile(me, None);
        self.api_get_once(PROGRAM_REWARDS.0, PROGRAM_REWARDS.1);
        self.profiles.contains_key(&(me, None)) && self.api_results.contains_key(PROGRAM_REWARDS.0)
    }

    /// Nitro Home for Nitro subscribers.
    pub(crate) fn nitro_subscriber_ui(&mut self, ui: &mut Ui) -> bool {
        if !self.nitro_home_ready() {
            return false;
        }
        let ctx = ui.ctx().clone();
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(shown_id(), pass));
        let t = self.theme.clone();
        let me = self.store.me.clone().unwrap_or_default();
        let now = Local::now();
        let since = self.profiles.get(&(me.id, None)).and_then(|p| p.as_ref().ok()).and_then(|p| p.premium_since.as_deref()).and_then(super::store::parse_time);
        let tenure = since.and_then(|s| tenure(s, now));
        let orbs = match self.api_results.get(PROGRAM_REWARDS.0) {
            Some(Ok(v)) => nitro_orbs(v),
            _ => None,
        };
        let explore = self.explore_cards(tenure.as_ref(), orbs, now);
        let (featured, rewards) = self.reward_cards(now);
        let carousel_id = Id::new("nitro_subscriber_carousel");
        let mut carousel: Carousel = ctx.data(|d| d.get_temp(carousel_id)).unwrap_or_default();
        let favorites = self.favorite_cards(&explore, carousel.tab, tenure.as_ref(), orbs);

        let page = ui.max_rect();
        ui.painter().rect_filled(page, 0.0, t.bg_primary);
        let mut go = None;
        let out = ScrollArea::vertical().id_salt("nitro_subscriber").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            let w = ui.available_width();
            let col = (w - 80.0).clamp(320.0, COLUMN);
            let top = ui.cursor().top();
            let left = ui.max_rect().left() + (w - col) / 2.0;
            let cols = if col >= 900.0 {
                3
            } else if col >= 560.0 {
                2
            } else {
                1
            };
            let card_w = (col - GAP * (cols - 1) as f32) / cols as f32;
            let rows = |n: usize| n.div_ceil(cols) as f32;
            let grid_h = |n: usize| if n == 0 { 0.0 } else { rows(n) * (CARD_H + GAP) - GAP };

            // Where everything goes, Discord's spacing from the top down.
            let explore_bottom = top + EXPLORE_TOP + HEADING_TO_CARDS + grid_h(explore.len());
            let rewards_top = explore_bottom + SECTION_GAP;
            let has_rewards = featured.is_some() || !rewards.is_empty();
            let featured_h = if featured.is_some() { CARD_H + GAP } else { 0.0 };
            let rewards_bottom = if has_rewards { rewards_top + HEADING_TO_CARDS + featured_h + grid_h(rewards.len()) - if rewards.is_empty() { GAP } else { 0.0 } } else { explore_bottom };
            let favorites_top = rewards_bottom + SECTION_GAP;
            let tabs_top = favorites_top + 58.0;
            let fav_cards_top = tabs_top + 74.0;
            let gift_top = fav_cards_top + CARD_H + 94.0;
            let footer_top = gift_top + GIFT_H + 95.0;
            let _ = ui.allocate_exact_size(vec2(w, footer_top + 85.0 - top), Sense::hover());

            backdrop(ui, Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(w, BACKDROP_H)));
            if col >= 900.0 {
                hero_art(ui, left + col - 442.0, top + GREETING_TOP);
            }
            greeting(ui, &t, &me, left, top, col, now);

            heading(ui, &t, left, top + EXPLORE_TOP, col, "Explore What's New");
            for (i, c) in explore.iter().enumerate() {
                let at = pos2(left + (i % cols) as f32 * (card_w + GAP), top + EXPLORE_TOP + HEADING_TO_CARDS + (i / cols) as f32 * (CARD_H + GAP));
                card(ui, &t, Rect::from_min_size(at, vec2(card_w, CARD_H)), c, &mut go);
            }

            if has_rewards {
                heading(ui, &t, left, rewards_top, col, "Nitro Rewards");
                let mut y = rewards_top + HEADING_TO_CARDS;
                if let Some(f) = &featured {
                    featured_card(ui, Rect::from_min_size(pos2(left, y), vec2(col, CARD_H)), f, &mut go);
                    y += CARD_H + GAP;
                }
                for (i, c) in rewards.iter().enumerate() {
                    let at = pos2(left + (i % cols) as f32 * (card_w + GAP), y + (i / cols) as f32 * (CARD_H + GAP));
                    card(ui, &t, Rect::from_min_size(at, vec2(card_w, CARD_H)), c, &mut go);
                }
            }

            heading(ui, &t, left, favorites_top, col, "Check Out These Nitro Favorites");
            if let Some(tab) = favorite_tabs(ui, &t, left, tabs_top, carousel.tab) {
                carousel = Carousel { tab, offset: 0.0 };
            }
            carousel.offset = carousel_ui(ui, &t, left, col, fav_cards_top, &favorites, carousel, &mut go);

            gift_banner(ui, &t, Rect::from_min_size(pos2(left, gift_top), vec2(col, GIFT_H)), &mut go);
            picture(ui, FOOTER, Rect::from_min_size(pos2(left + col / 2.0 - 56.0, footer_top), vec2(112.0, 85.0)));
        });
        ctx.data_mut(|d| d.insert_temp(carousel_id, carousel));
        nav_bar(ui, &t, out.inner_rect, out.state.offset.y, &mut go);
        if let Some(go) = go {
            self.go_nitro(go, me);
        }
        true
    }

    fn go_nitro(&mut self, go: Go, me: discord::model::User) {
        match go {
            Go::Settings(tab) => {
                self.settings_tab = tab;
                self.settings_open = true;
            }
            Go::Page(page) => self.open_store_page(page),
            Go::Profile => self.open_full_profile(me, None),
            Go::Perk(id) => self.ctx.open_url(egui::OpenUrl::new_tab(format!("https://discord.com/store?perk={id}"))),
            Go::Gift => self.ctx.open_url(egui::OpenUrl::new_tab(GIFT_URL)),
        }
    }

    /// The Orb cards (Discord's `useNorbsCards`): the monthly drop while
    /// there is one, and the Quest bonus.
    fn orb_cards(&self, orbs: Option<u64>) -> (Option<Card>, Option<Card>) {
        let drop = orbs.filter(|_| !self.store.apex.on(ORB_DROPS_ENDED)).map(|n| {
            let art = Art::Picture(ORB_DROP_ART.to_owned(), 234.0);
            let end = local_date(ORB_DROPS_END);
            let card = if self.store.apex.on(ORB_DROPS_ENDING) {
                let date = end.map(|d| crate::dates::format(&d, crate::dates::Format::LongDate)).unwrap_or_default();
                let mut c = Card::new("nitroOrbsRewards", "One last Orb drop", trf("Monthly Orb drops end on {date}. Any Orbs you've already earned are yours to keep.", &[("date", &date)]), art);
                let short = end.map(|d| crate::dates::format(&d, crate::dates::Format::ShortMonthDay)).unwrap_or_default();
                c.pill = Some(trf("Ends {expiryDate}", &[("expiryDate", &short)]));
                c
            } else {
                Card::new("nitroOrbsRewards", "Orbs on repeat", trf("Enjoy {orbsCount} Orbs every month, just for having Nitro.", &[("orbsCount", &n)]), art)
            };
            card.cta("Spend Orbs", Go::Page(StorePage::Shop))
        });
        let bonus = self.store.apex.on(QUEST_ORB_MULTIPLIER).then(|| {
            let text = trf("Now your Quest wins become mega wins with {bonusOrbMultiplier}x rewards when you subscribe to Nitro. Cancel anytime", &[("bonusOrbMultiplier", &1.2)]);
            Card::new("orbMultiplier", "Win more Orbs with Nitro", text, content(ORB_MULTIPLIER_ART, 280.0)).take_me_there(Go::Page(StorePage::Quests))
        });
        (drop, bonus)
    }

    /// Explore What's New, put together as Discord's `useWhatsNewCards` does.
    fn explore_cards(&self, tenure: Option<&Tenure>, orbs: Option<u64>, now: DateTime<Local>) -> Vec<Card> {
        let (drop, bonus) = self.orb_cards(orbs);
        let mut list: Vec<Card> = [drop, bonus].into_iter().flatten().collect();
        list.extend([DISPLAY_NAME_STYLES, CLIENT_THEMES, PERMADECOS, CUSTOM_APP_ICONS].iter().map(|p| p.card(self.theme.light)));
        if let Some(tn) = tenure {
            let mut c = Card::new("tenureBadge", "", tn.line.clone(), Art::Picture(tn.tier.art(), 276.0));
            c.title = tr(tn.tier.name).to_owned();
            c.pill = Some(tr("Reward").to_owned());
            c.caption = Some(Caption::Text(trf("Subscriber since {date}", &[("date", &crate::dates::format(&tn.since, crate::dates::Format::Date))])));
            c.progress = Some(tn.progress);
            list.insert(0, c.take_me_there(Go::Profile));
        }
        if self.store.apex.on(UPLOADS_1GB) {
            list.insert(2.min(list.len()), Card::new("nitroFileUpload1gb", "1GB Uploads", tr("Your upload limit just jumped to 1GB.").to_owned(), content(UPLOADS_ART, 288.0)));
        }
        if self.store.apex.on(VICE_CITY) && local_date(VICE_CITY_END).is_some_and(|end| now < end) {
            let mut c = Card::new("hexagonCampaign", "Give Discord a Vice City Makeover", tr("Try the Vice City Theme: custom theme, app icon and font!").to_owned(), content(VICE_CITY_ART, 256.0));
            c.pill = Some(tr("New").to_owned());
            list.insert(2.min(list.len()), c.cta("Try it out", Go::Settings(SettingsTab::Appearance)));
        }
        list.truncate(6);
        list
    }

    /// Nitro Rewards: the wide YouTube offer, then the partners' cards
    /// (Discord's `useThirdPartyPerkCards`), by the account's experiments.
    fn reward_cards(&self, now: DateTime<Local>) -> (Option<Featured>, Vec<Card>) {
        let apex = &self.store.apex;
        let featured = apex.on(YOUTUBE).then(|| Featured {
            id: "youtube3PP",
            background: YOUTUBE_BACKGROUND,
            tint: YOUTUBE_TINT,
            logo: (YOUTUBE_LOGO, 96.0),
            title: tr("Level up your YouTube with Premium").to_uppercase(),
            text: tr("Eligible users get 20% off 6 months of YouTube Premium with Nitro. New to Premium? Your first month’s on us. Watch without ads, offline, and in the background. Terms apply.")
                .to_owned(),
            cta: tr("Unlock Reward").to_owned(),
        });
        // A new code each month: how far into this one.
        let days_in_month = local_date((now.year() + i32::from(now.month() == 12), now.month() % 12 + 1, 1)).map_or(30, |next| (next - chrono::Duration::days(1)).day());
        let month = now.day() as f32 / days_in_month as f32;
        let partner = |id: &'static str, title: &str, text: String, background: &'static str, tint: Color32, logo: (&'static str, f32)| {
            let mut c = Card::new(id, title, text, Art::Cover(background, tint));
            c.caption = Some(Caption::Logo(logo.0, logo.1));
            c
        };
        let mut cards = Vec::new();
        if apex.on(XBOX) {
            let text = tr("50+ games, 10 hours of cloud gaming a month, and up to $25 in Rewards. Let’s play.").to_owned();
            cards.push(partner("xgppPerk", "Xbox Game Pass", text, XBOX_BACKGROUND, XBOX_TINT, (XBOX_LOGO, 163.0)).cta("Xbox Game Pass", Go::Perk("xgppPerk")));
        }
        if apex.on(LOGITECH) {
            let text = trf("Claim {discountPercent}% off at Logitech G each month, plus one-time discounts on PRO Series sim racing gear and new products. Terms apply.", &[("discountPercent", &30)]);
            let mut c = partner("logitech3PP", "Upgrade your setup for less", text, LOGITECH_BACKGROUND, GEAR_TINT, (LOGITECH_LOGO, 75.0));
            c.progress = Some(month);
            cards.push(c.take_me_there(Go::Perk("logitech3PP")));
        }
        if apex.on(STEELSERIES) {
            let text = tr("Get a new SteelSeries discount code every month with Nitro. Eligible on a purchase of $20 or more. No blackout periods. Sale items included.").to_owned();
            let mut c = partner("3p", "Gear up and save", text, STEELSERIES_BACKGROUND, GEAR_TINT, (STEELSERIES_LOGO, 144.0));
            c.progress = Some(month);
            cards.push(c.take_me_there(Go::Perk("3p")));
        }
        (featured, cards)
    }

    /// The favourites under `tab`, without what Explore What's New shows.
    fn favorite_cards(&self, explore: &[Card], tab: usize, tenure: Option<&Tenure>, orbs: Option<u64>) -> Vec<Card> {
        let bit = 1u8 << tab.min(TABS.len() - 1);
        let light = self.theme.light;
        let mut list: Vec<Card> = Vec::new();
        for p in FAVORITES.iter().filter(|p| p.tabs & bit != 0) {
            list.push(p.card(light));
            if p.id == "moreEmojis" && bit & (BEST | UPGRADES) != 0 {
                let text = if self.store.apex.on(UPLOADS_1GB) {
                    trf("Send files up to {maxFileSize}. Perfect for game clips, art, and more.", &[("maxFileSize", &"1GB")])
                } else {
                    trf("Send files up to {maxSizeMb}MB. Perfect for game clips, art, and more.", &[("maxSizeMb", &500)])
                };
                list.push(Card::new("largeUploads", "Larger file uploads", text, content(UPLOADS_ART, 288.0)));
            }
            if p.id == "earlyAccess" {
                let art = tenure.map_or_else(|| Art::Picture(TIERS[3].badge(), 160.0), |tn| Art::Picture(tn.tier.badge(), 160.0));
                list.push(Card::new("badge", "Subscriber badge", tr("A special badge, just for Nitro members. The longer you subscribe, the cooler it gets.").to_owned(), art));
            }
        }
        if bit == VIP {
            let (drop, bonus) = self.orb_cards(orbs);
            list.extend([drop, bonus].into_iter().flatten());
            list.push(PERMADECOS.card(light));
        }
        list.retain(|c| !explore.iter().any(|e| e.id == c.id));
        list
    }
}

/// Discord's gradient across the page's top: solid to 60 % of its height,
/// then fading out.
fn backdrop(ui: &Ui, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    // (A soft gradient: a small texture, stretched, looks the same.)
    let image = egui::Image::new(BACKDROP).show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), vec2(512.0, 512.0)) else { return };
    let mut mesh = Mesh::with_texture(texture.id);
    for (v, alpha) in [(0.0, 1.0), (0.6, 1.0), (1.0, 0.0)] {
        let y = rect.top() + rect.height() * v;
        let color = Color32::WHITE.gamma_multiply(alpha);
        mesh.vertices.push(egui::epaint::Vertex::new(pos2(rect.left(), y), pos2(0.0, v), color));
        mesh.vertices.push(egui::epaint::Vertex::new(pos2(rect.right(), y), pos2(1.0, v), color));
    }
    for row in 0..2u32 {
        let i = row * 2;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 2, i + 3);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// The hero's still: Wumpus among the star, the Orb, the key and the bolt,
/// in a 442 px box at the column's right.
fn hero_art(ui: &Ui, left: f32, top: f32) {
    picture(ui, HERO_WUMPUS, Rect::from_min_size(pos2(left + 60.0, top - 20.0), vec2(250.0, 250.0)));
    picture(ui, STAR, Rect::from_min_size(pos2(left + 55.0, top - 30.0), vec2(60.0 * 0.92, 60.0)));
    picture(ui, ORB, Rect::from_min_size(pos2(left + 310.0, top + 25.0), vec2(32.0 * 0.97, 32.0)));
    picture(ui, KEY, Rect::from_min_size(pos2(left + 20.0, top + 120.0), vec2(58.0 * 1.09, 58.0)));
    picture_tall(ui, BOLT, left + 342.0, top + 150.0, 62.0);
}

/// "GOOD EVENING," over your avatar (with its decoration) and styled name.
fn greeting(ui: &Ui, t: &Theme, me: &discord::model::User, left: f32, top: f32, col: f32, now: DateTime<Local>) {
    let english = match chrono::Timelike::hour(&now) {
        5..=11 => "Good Morning,",
        12..=16 => "Good Afternoon,",
        _ => "Good Evening,",
    };
    let g = text(ui, &tr(english).to_uppercase(), ginto(32.0), t.header_primary, col, 34.0, false, 0.0);
    ui.painter().galley(pos2(left, top + GREETING_TOP), g, t.header_primary);
    let row = top + GREETING_TOP + 34.0 + 12.0;
    let avatar = Rect::from_min_size(pos2(left, row + 6.0), vec2(56.0, 56.0));
    super::paint_avatar(ui, avatar, Some(super::avatar_uri(me, 112, false)), me.display_name());
    if let Some(deco) = super::decoration_uri(me, false) {
        picture(ui, &deco, Rect::from_center_size(avatar.center(), vec2(67.2, 67.2)));
    }
    super::paint_styled_name(ui.painter(), pos2(avatar.right() + 18.0, row + NAME_ROW / 2.0), Align2::LEFT_CENTER, me.display_name(), FontId::proportional(44.0), me, t.header_primary);
}

/// A section's heading: Ginto, uppercase, from `left`.
fn heading(ui: &Ui, t: &Theme, left: f32, top: f32, col: f32, english: &str) {
    let g = text(ui, &tr(english).to_uppercase(), ginto(24.0), t.header_primary, col, 26.0, false, 0.0);
    ui.painter().galley(pos2(left, top), g, t.header_primary);
}

/// The cards' colours: background, edge, title, words, caption. Dark even
/// in a light theme, as Discord keeps them.
fn card_colors(t: &Theme) -> [Color32; 5] {
    if t.light {
        [DARK_CARD, DARK_RING, DARK_TITLE, DARK_TEXT, DARK_MUTED]
    } else {
        [t.surface_high, t.border_subtle, t.header_primary, t.text_normal, t.text_muted]
    }
}

/// CSS `cubic-bezier(.36, .35, .1, 1.23)`: how Discord's cards open on
/// hover, overshooting a little.
fn card_ease(x: f32) -> f32 {
    cubic_bezier((0.36, 0.35), (0.1, 1.23), x)
}

fn cubic_bezier(p1: (f32, f32), p2: (f32, f32), x: f32) -> f32 {
    let curve = |a: f32, b: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * s * a + 3.0 * (1.0 - s) * s * s * b + s * s * s;
    let slope = |a: f32, b: f32, s: f32| 3.0 * (1.0 - s) * (1.0 - s) * a + 6.0 * (1.0 - s) * s * (b - a) + 3.0 * s * s * (1.0 - b);
    let mut s = x.clamp(0.0, 1.0);
    for _ in 0..8 {
        let d = slope(p1.0, p2.0, s);
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - (curve(p1.0, p2.0, s) - x) / d).clamp(0.0, 1.0);
    }
    curve(p1.1, p2.1, s)
}

/// How far a card is opened by the pointer (0 to 1, a little past 1 as it
/// overshoots).
fn hover(ui: &Ui, id: Id, on: bool) -> f32 {
    if !motion::enabled() {
        return if on { 1.0 } else { 0.0 };
    }
    ui.ctx().animate_bool_with_time_and_easing(id, on, 0.4, card_ease)
}

fn layout(ui: &Ui, s: &str, font: FontId, color: Color32, wrap: f32, line_height: f32, max_rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(s.to_owned(), TextFormat { font_id: font, color, line_height: Some(line_height), ..Default::default() });
    job.wrap.max_width = wrap.max(1.0);
    job.wrap.max_rows = max_rows;
    job.wrap.overflow_character = Some('…');
    ui.fonts(|f| f.layout_job(job))
}

/// A picture `w` wide (its own shape tall), centred on `center`, scaled by `scale`.
fn art_at(ui: &Ui, url: &str, center: Pos2, w: f32, scale: f32) {
    let image = egui::Image::new(url).show_loading_spinner(false);
    // (One size asked for, so the same texture serves while it scales.)
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), vec2(w, w)) else { return };
    let size = vec2(w, w * texture.size.y / texture.size.x.max(1.0)) * scale;
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(texture.id, Rect::from_center_size(center, size), uv, Color32::WHITE);
}

/// A veil from `top` down to the bottom of `rect` (rounded by 16 below),
/// fading in over its first 80 px as Discord's mask does.
fn veil(ui: &Ui, rect: Rect, top: f32, color: Color32) {
    let area = Rect::from_min_max(pos2(rect.left(), top.max(rect.top())), rect.max);
    if area.height() <= 0.0 {
        return;
    }
    const RAMP: [(f32, f32); 5] = [(0.0, 0.0), (12.0, 0.35), (36.0, 0.7), (60.0, 0.92), (80.0, 1.0)];
    let strength = |y: f32| {
        let d = y - area.top();
        RAMP.windows(2).find(|w| d <= w[1].0).map_or(1.0, |w| w[0].1 + (w[1].1 - w[0].1) * ((d - w[0].0) / (w[1].0 - w[0].0)).clamp(0.0, 1.0))
    };
    let rows = (area.height() / 8.0).ceil().max(1.0) as usize;
    super::gradient::shaded(ui.painter(), area, 16.0, 1, rows, |q| color.gamma_multiply(strength(q.y)));
}

/// One perk card. Hovered, its line opens up to five rows, its picture
/// shrinks a little and its button slides up from the bottom.
fn card(ui: &mut Ui, t: &Theme, rect: Rect, c: &Card, go: &mut Option<Go>) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let id = Id::new(("nitro_card", c.id));
    let resp = ui.interact(rect, id, Sense::hover());
    let h = hover(ui, id.with("hover"), resp.contains_pointer());
    let [bg, ring, title_color, text_color, muted] = card_colors(t);
    let inner = rect.width() - 40.0;
    let title = layout(ui, &c.title, bold_font(20.0), title_color, inner, 24.0, 2);
    let line = layout(ui, &c.text, FontId::proportional(14.0), text_color, inner, 18.0, 1);
    let full = layout(ui, &c.text, FontId::proportional(14.0), text_color, inner, 18.0, 5);
    let caption = match &c.caption {
        Some(Caption::Text(s)) => Some((layout(ui, s, FontId::proportional(14.0), muted, inner, 18.0, 1), 18.0)),
        _ => None,
    };
    let caption_h = match &c.caption {
        Some(Caption::Text(_)) => 18.0 + 4.0,
        Some(Caption::Logo(..)) => 23.0 + 4.0,
        None => 0.0,
    };
    // From the bottom up: the button's room (opening), the progress bar,
    // the line, the title, the caption.
    let column = |open: f32| {
        let mut y = rect.bottom() - 20.0 - if c.cta.is_some() { (36.0 + 16.0) * open } else { 0.0 };
        let bar = c.progress.map(|_| {
            let bar = Rect::from_min_max(pos2(rect.left() + 20.0, y - 4.0), pos2(rect.right() - 20.0, y));
            y -= 4.0 + 12.0;
            bar
        });
        let line_h = 18.0 + (full.size().y.max(18.0) - 18.0) * open.clamp(0.0, 1.0);
        let line_top = y - line_h;
        let title_top = line_top - 4.0 - title.size().y;
        (bar, line_top, line_h, title_top, title_top - caption_h)
    };
    let (_, _, _, _, rest_top) = column(0.0);
    let (bar, line_top, line_h, title_top, first_top) = column(h);

    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 16.0, bg);
    match &c.art {
        Art::Cover(url, tint) => {
            cover(ui, url, rect, 16.0);
            // Discord blurs the picture under a veil of 20 % the partner's
            // colour and 15 % the card's; without the blur RustCord veils it
            // more, so the words stay as readable.
            let veil_color = tint.lerp_to_gamma(bg, 15.0 / 35.0).gamma_multiply(0.8 + 0.08 * h.clamp(0.0, 1.0));
            veil(ui, rect, first_top - 32.0, veil_color);
        }
        Art::Picture(url, w) => {
            // (Centred between the card's top padding and the words.)
            let center = pos2(rect.center().x, rect.top() + (rest_top - rect.top()) / 2.0);
            art_at(ui, url, center, w.min(inner), 1.0 - 0.1 * h);
            if h > 0.001 {
                veil(ui, rect, first_top - 40.0, bg.gamma_multiply(h.clamp(0.0, 1.0)));
            }
        }
    }
    p.rect_stroke(rect.shrink(0.5), 15.5, Stroke::new(1.0_f32, ring));
    if let Some(pill) = &c.pill {
        let g = ui.painter().layout_no_wrap(pill.to_uppercase(), bold_font(12.0), PILL_TEXT);
        let r = Rect::from_min_size(rect.min + vec2(24.0, 24.0), vec2(g.size().x + 16.0, 20.0));
        p.rect_filled(r, 10.0, Color32::WHITE);
        p.galley(pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0), g, PILL_TEXT);
    }
    match (&c.caption, caption) {
        (_, Some((g, _))) => p.galley(pos2(rect.left() + 20.0, first_top), g, muted),
        (Some(Caption::Logo(url, w)), None) => picture(ui, url, Rect::from_min_size(pos2(rect.left() + 20.0, first_top + 1.5), vec2(*w, 20.0))),
        _ => {}
    }
    p.galley(pos2(rect.left() + 20.0, title_top), title, title_color);
    let shown = if h > 0.001 { full } else { line };
    p.with_clip_rect(Rect::from_min_max(pos2(rect.left(), line_top), pos2(rect.right(), line_top + line_h)).intersect(p.clip_rect())).galley(pos2(rect.left() + 20.0, line_top), shown, text_color);
    if let (Some(bar), Some(v)) = (bar, c.progress) {
        p.rect_filled(bar, 5.0, TRACK);
        let fill = Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * v, bar.bottom()));
        if fill.width() > 0.5 {
            super::gradient::rounded_rect(&p, fill, 2.0, 90.0, &[(0.0, PROGRESS.0), (1.0, PROGRESS.1)]);
        }
    }
    // The button slides up from below the card as it opens.
    if let Some((label, target)) = &c.cta {
        if h > 0.001 {
            let slide = (1.0 - h) * 60.0;
            let r = Rect::from_min_max(pos2(rect.left() + 20.0, rect.bottom() - 60.0 + slide), pos2(rect.right() - 20.0, rect.bottom() - 20.0 + slide));
            let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            child.set_opacity(h.clamp(0.0, 1.0));
            let mut b = button(&mut child, r, id.with("cta"), Look::White, label, None, medium(16.0));
            if matches!(target, Go::Perk(_)) {
                b = b.on_hover_text(tr("Opens on discord.com"));
            }
            if b.clicked() {
                *go = Some(target.clone());
            }
        }
    }
}

/// Nitro Rewards' wide card: the partner's picture, darkened towards the
/// words at the bottom left.
fn featured_card(ui: &mut Ui, rect: Rect, f: &Featured, go: &mut Option<Go>) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    cover(ui, f.background, rect, 16.0);
    // Discord's veils: its dark wash past 44 % along 245°, and the partner's
    // colour from beyond the bottom-left corner.
    let wash = crate::style::rgba(43, 9, 23, 89);
    let (cx, cy, rx, ry) = (rect.left() - 0.4089 * rect.width(), rect.top() + 1.1 * rect.height(), 1.8107 * rect.width(), 1.2233 * rect.height());
    super::gradient::shaded(ui.painter(), rect, 16.0, 24, 12, |q| {
        let along = super::gradient::along(rect, 245.0, q);
        let wash = wash.gamma_multiply(((along - 0.44) / 0.16).clamp(0.0, 1.0));
        let reach = (((q.x - cx) / rx).powi(2) + ((q.y - cy) / ry).powi(2)).sqrt();
        let tint = f.tint.gamma_multiply((1.0 - reach).clamp(0.0, 1.0));
        // (The tint over the wash.)
        let [r, g, b, a] = tint.to_array();
        let keep = 1.0 - a as f32 / 255.0;
        let [wr, wg, wb, wa] = wash.to_array();
        let mix = |top: u8, under: u8| (top as f32 + under as f32 * keep).round().min(255.0) as u8;
        Color32::from_rgba_premultiplied(mix(r, wr), mix(g, wg), mix(b, wb), mix(a, wa))
    });
    let left = rect.left() + 20.0;
    let cta = ui.painter().layout_no_wrap(f.cta.clone(), medium(16.0), Color32::BLACK);
    let button_rect = Rect::from_min_size(pos2(left, rect.bottom() - 60.0), vec2(cta.size().x + 32.0, 40.0));
    let words = text(ui, &f.text, FontId::proportional(14.0), Color32::WHITE, 550.0_f32.min(rect.width() - 40.0), 18.0, false, 0.0);
    let line_top = button_rect.top() - 20.0 - words.size().y;
    let title = text(ui, &f.title, ginto(32.0), Color32::WHITE, 510.0_f32.min(rect.width() - 40.0), 34.0, false, 0.0);
    let title_top = line_top - 4.0 - title.size().y;
    picture(ui, f.logo.0, Rect::from_min_size(pos2(left, title_top - 4.0 - 27.0 + 1.5), vec2(f.logo.1, 24.0)));
    ui.painter().galley(pos2(left, title_top), title, Color32::WHITE);
    ui.painter().galley(pos2(left, line_top), words, Color32::WHITE);
    if button(ui, button_rect, Id::new(("nitro_featured", f.id)), Look::White, &f.cta, None, medium(16.0)).on_hover_text(tr("Opens on discord.com")).clicked() {
        *go = Some(Go::Perk(f.id));
    }
}

/// The favourites' tabs; the one clicked.
fn favorite_tabs(ui: &mut Ui, t: &Theme, left: f32, top: f32, picked: usize) -> Option<usize> {
    let mut x = left;
    let mut clicked = None;
    for (i, label) in TABS.iter().enumerate() {
        let g = ui.painter().layout_no_wrap(tr(label).to_owned(), medium(16.0), t.header_primary);
        let r = Rect::from_min_size(pos2(x, top), vec2(g.size().x + 24.0, 34.0));
        let resp = ui.interact(r, Id::new(("nitro_subscriber_tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let edge = if i == picked { Stroke::new(1.0_f32, BLURPLE) } else { Stroke::NONE };
        ui.painter().rect(r, 17.0, if resp.hovered() { TAB_HOVER } else { TAB }, edge);
        ui.painter().galley(pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0), g, t.header_primary);
        if resp.clicked() && i != picked {
            clicked = Some(i);
        }
        x = r.right() + 16.0;
    }
    clicked
}

/// The favourites in a row that scrolls sideways by Discord's arrows. The
/// row's new offset.
#[allow(clippy::too_many_arguments)]
fn carousel_ui(ui: &mut Ui, t: &Theme, left: f32, col: f32, top: f32, cards: &[Card], carousel: Carousel, go: &mut Option<Go>) -> f32 {
    let width = 4.0 + cards.len() as f32 * FAV_STEP - (FAV_STEP - FAV_W) + 4.0;
    let max = (width - col).max(0.0);
    let page = ((col / FAV_STEP).floor().max(1.0)) * FAV_STEP;
    let mut target = carousel.offset.clamp(0.0, max);
    let id = Id::new(("nitro_subscriber_row", carousel.tab));
    let shown = if motion::enabled() { ui.ctx().animate_value_with_time(id, target, 0.3) } else { target };
    let clip = Rect::from_min_max(pos2(left - 8.0, top - 8.0), pos2(left + col, top + CARD_H + 8.0)).intersect(ui.clip_rect());
    let mut row = ui.new_child(UiBuilder::new().max_rect(clip));
    row.set_clip_rect(clip);
    for (i, c) in cards.iter().enumerate() {
        let x = left + 4.0 + i as f32 * FAV_STEP - shown;
        card(&mut row, t, Rect::from_min_size(pos2(x, top), vec2(FAV_W, CARD_H)), c, go);
    }
    let y = top + 174.0;
    let arrow = |ui: &mut Ui, x: f32, glyph: &str, key: &str| {
        let r = Rect::from_min_size(pos2(x, y), vec2(40.0, 40.0));
        let resp = ui.interact(r, Id::new(("nitro_subscriber_arrow", key)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().rect(r, 8.0, if resp.hovered() { Color32::from_black_alpha(170) } else { GLASS_DARK }, Stroke::new(1.0_f32, GLASS_EDGE));
        ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon_font(24.0), Color32::WHITE);
        resp.clicked()
    };
    if target > 0.5 && arrow(ui, left + 4.0, icon::ARROW_LEFT, "left") {
        target = (target - page).max(0.0);
    }
    if target < max - 0.5 && arrow(ui, left + col - 52.0, icon::ARROW_RIGHT, "right") {
        target = (target + page).min(max);
    }
    target
}

/// Gift Nitro's banner: the words and button on the left, Discord's
/// picture on the right.
fn gift_banner(ui: &mut Ui, t: &Theme, rect: Rect, go: &mut Option<Go>) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let [bg, ..] = card_colors(t);
    ui.painter().rect_filled(rect, 16.0, bg);
    // (Discord's purple, at 30 % in a layer at 30 %.)
    let purple = |r: u8, g: u8, b: u8| crate::style::rgba(r, g, b, 23);
    super::gradient::rounded_rect(ui.painter(), rect, 16.0, 270.0, &[(0.0, purple(36, 26, 92)), (1.0, purple(84, 56, 160))]);
    ui.painter().rect_stroke(rect.shrink(0.5), 15.5, Stroke::new(1.0_f32, GLASS_EDGE));
    let art = Rect::from_min_size(pos2(rect.right() - 13.0 - 542.0, rect.top() + 13.0), vec2(542.0, 428.0));
    if rect.width() >= 1000.0 {
        picture(ui, GIFT_ART, art);
    }
    let wrap = 584.0_f32.min(rect.width() - 74.0);
    let title = text(ui, tr("Gift Nitro"), bold_font(32.0), t.header_primary, wrap, 40.0, false, 0.0);
    let words = text(ui, tr("Gift someone Nitro to give them access to profile customization, emoji, and superpowered chat features."), medium(16.0), t.text_normal, wrap, 20.0, false, 0.0);
    let h = title.size().y + 12.0 + words.size().y + 24.0 + 40.0;
    let x = rect.left() + 37.0;
    let top = rect.center().y - h / 2.0;
    let words_top = top + title.size().y + 12.0;
    let button_top = words_top + words.size().y + 24.0;
    ui.painter().galley(pos2(x, top), title, t.header_primary);
    ui.painter().galley(pos2(x, words_top), words, t.text_normal);
    let b = Rect::from_min_size(pos2(x, button_top), vec2(121.0, 40.0));
    if button(ui, b, Id::new("nitro_subscriber_gift"), Look::Glass, "Gift Nitro", Some(("gift", 20.0)), medium(16.0)).on_hover_text(tr("Opens on discord.com")).clicked() {
        *go = Some(Go::Gift);
    }
}

/// The bar over the page: Nitro's wheel and wordmark, and Gift Nitro. The
/// page shows through it; RustCord darkens it as the page scrolls under.
fn nav_bar(ui: &mut Ui, t: &Theme, view: Rect, offset: f32, go: &mut Option<Go>) {
    let bar = Rect::from_min_size(view.min, vec2(view.width(), NAV_H));
    let shade = (offset / 120.0).clamp(0.0, 1.0);
    if shade > 0.0 {
        ui.painter().rect_filled(bar, 0.0, t.bg_primary.gamma_multiply(0.92 * shade));
    }
    glyph(ui, "nitro", t.header_primary, pos2(bar.left() + 28.0, bar.center().y), 24.0);
    ui.painter().text(pos2(bar.left() + 46.0, bar.center().y), Align2::LEFT_CENTER, "NITRO", FontId::new(16.0, egui::FontFamily::Name(crate::style::GINTO_BLACK_ITALIC.into())), t.header_primary);
    let gift = Rect::from_min_size(pos2(bar.right() - 16.0 - 101.0, bar.top() + 8.0), vec2(101.0, 32.0));
    if button(ui, gift, Id::new("nitro_subscriber_bar_gift"), Look::Dark, "Gift Nitro", Some(("gift", 16.0)), medium(14.0)).on_hover_text(tr("Opens on discord.com")).clicked() {
        *go = Some(Go::Gift);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(y: i32, m: u32, d: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap()
    }

    #[test]
    fn tenure_names_the_tier_and_whats_next() {
        // A subscriber since 3 September 2025, seen on 12 December 2026.
        let tn = tenure(at(2025, 9, 3), at(2026, 12, 12)).unwrap();
        assert_eq!((tn.tier.name, tn.line.as_str()), ("Nitro Platinum", "1 Year"));
        assert!(tn.progress > 0.6 && tn.progress < 0.7, "{}", tn.progress);
        // Ten days before Diamond, and two months before it.
        assert_eq!(tenure(at(2025, 9, 3), at(2027, 8, 24)).unwrap().line, "10 days to Nitro Diamond");
        assert_eq!(tenure(at(2025, 9, 3), at(2027, 9, 2)).unwrap().line, "1 day to Nitro Diamond");
        assert_eq!(tenure(at(2025, 9, 3), at(2027, 8, 2)).unwrap().line, "2 months to Nitro Diamond");
        assert_eq!(tenure(at(2025, 9, 3), at(2027, 7, 1)).unwrap().line, "3 months to Nitro Diamond");
        // Opal is the last tier; under a month there is none yet.
        let opal = tenure(at(2019, 1, 1), at(2026, 12, 12)).unwrap();
        assert_eq!((opal.tier.name, opal.line.as_str(), opal.progress), ("Nitro Opal", "6 Years", 1.0));
        assert!(tenure(at(2026, 12, 1), at(2026, 12, 12)).is_none());
    }

    #[test]
    fn whole_months_count_calendar_months() {
        assert_eq!(whole_months(at(2025, 9, 3), at(2025, 10, 2)), 0);
        assert_eq!(whole_months(at(2025, 9, 3), at(2025, 10, 3)), 1);
        assert_eq!(whole_months(at(2025, 9, 3), at(2026, 12, 12)), 15);
    }

    #[test]
    fn the_nitro_programs_orbs_are_read_from_the_rewards() {
        let rewards = json!([{ "reward_program": 1, "reward_amount": 9 }, { "reward_program": 0, "reward_amount": 250, "program_current_state": "active" }]);
        assert_eq!(nitro_orbs(&rewards), Some(250));
        assert_eq!(nitro_orbs(&json!({ "rewards": [{ "reward_program": "0", "reward_amount": 250 }] })), Some(250));
        assert_eq!(nitro_orbs(&json!([{ "reward_program": 0, "reward_amount": 0 }])), None);
        assert_eq!(nitro_orbs(&json!([])), None);
    }

    #[test]
    fn the_card_ease_overshoots_and_lands() {
        assert!(card_ease(0.0).abs() < 1e-4);
        assert!((card_ease(1.0) - 1.0).abs() < 1e-4);
        assert!((0.3..1.3).contains(&card_ease(0.5)));
        assert!((0..=100).any(|i| card_ease(i as f32 / 100.0) > 1.0), "it overshoots");
    }
}

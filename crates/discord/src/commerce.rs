//! Quests, the collectibles Shop and Nitro: the shapes RustCord reads from
//! `GET /quests/@me`, `GET /collectibles-shop` and
//! `GET /users/@me/billing/subscriptions` (only the fields it shows).

use crate::model::Id;
use serde::Deserialize;
use std::collections::HashMap;

const CDN: &str = "https://cdn.discordapp.com";

// ---- Quests -------------------------------------------------------------------

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestList {
    pub quests: Vec<Quest>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Quest {
    pub id: Id,
    pub config: QuestConfig,
    pub user_status: Option<QuestUserStatus>,
    /// Opaque, echoed back when enrolling.
    pub traffic_metadata_sealed: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestConfig {
    pub starts_at: String,
    pub expires_at: String,
    pub application: QuestApp,
    pub assets: QuestAssets,
    pub messages: QuestMessages,
    pub task_config_v2: Option<QuestTasks>,
    pub rewards_config: QuestRewards,
    pub cta_config: Option<QuestCta>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestApp {
    pub id: Id,
    pub name: String,
    pub link: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestAssets {
    pub hero: Option<String>,
    pub logotype_dark: Option<String>,
    pub game_tile_dark: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestMessages {
    pub quest_name: String,
    pub game_title: String,
    pub game_publisher: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestTasks {
    pub tasks: HashMap<String, QuestTask>,
    pub join_operator: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestTask {
    #[serde(rename = "type")]
    pub kind: String,
    /// Seconds to play / watch.
    pub target: u64,
    /// Video quests: the clip to watch.
    pub assets: Option<QuestTaskAssets>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestTaskAssets {
    pub video: Option<QuestVideoAsset>,
    pub video_low_res: Option<QuestVideoAsset>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestVideoAsset {
    /// Path on Discord's CDN (`quests/…/…_720.mp4`).
    pub url: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestRewards {
    pub rewards: Vec<QuestReward>,
    pub rewards_expire_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestReward {
    /// 1 in-game item, 3 avatar decoration, 4 Orbs.
    #[serde(rename = "type")]
    pub kind: u8,
    pub sku_id: Option<Id>,
    pub asset: Option<String>,
    pub messages: QuestRewardMessages,
    pub orb_quantity: Option<u64>,
    pub premium_orb_quantity: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestRewardMessages {
    pub name: String,
    pub name_with_article: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestCta {
    pub link: Option<String>,
    pub button_label: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestUserStatus {
    pub enrolled_at: Option<String>,
    pub completed_at: Option<String>,
    pub claimed_at: Option<String>,
    pub progress: HashMap<String, QuestProgress>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuestProgress {
    pub value: f64,
}

/// `https://cdn.discordapp.com/<path>` for a quest asset path.
pub fn quest_asset(path: &str) -> String {
    if path.starts_with("http") {
        path.to_string()
    } else {
        format!("{CDN}/{path}")
    }
}

impl Quest {
    pub fn hero_url(&self) -> Option<String> {
        self.config.assets.hero.as_deref().filter(|p| !p.is_empty() && *p != "PLACEHOLDER").map(quest_asset)
    }

    pub fn logo_url(&self) -> Option<String> {
        self.config.assets.logotype_dark.as_deref().filter(|p| !p.is_empty() && *p != "PLACEHOLDER").map(quest_asset)
    }

    pub fn reward(&self) -> Option<&QuestReward> {
        self.config.rewards_config.rewards.first()
    }

    /// The main task (desktop play or video first), if any.
    pub fn task(&self) -> Option<&QuestTask> {
        let tasks = &self.config.task_config_v2.as_ref()?.tasks;
        ["PLAY_ON_DESKTOP", "WATCH_VIDEO", "STREAM_ON_DESKTOP", "PLAY_ACTIVITY", "ACHIEVEMENT_IN_ACTIVITY", "WATCH_VIDEO_ON_MOBILE"]
            .iter()
            .find_map(|k| tasks.get(*k))
            .or_else(|| tasks.values().next())
    }

    /// The desktop video task and its MP4 (720p when offered).
    pub fn video(&self) -> Option<(&QuestTask, String)> {
        let task = self.config.task_config_v2.as_ref()?.tasks.get("WATCH_VIDEO")?;
        let assets = task.assets.as_ref()?;
        let v = assets.video_low_res.as_ref().or(assets.video.as_ref()).filter(|v| v.url.ends_with(".mp4"))?;
        Some((task, quest_asset(&v.url)))
    }

    /// Seconds already counted on the main task.
    pub fn progress_seconds(&self) -> f64 {
        let Some(task) = self.task() else { return 0.0 };
        self.user_status.as_ref().and_then(|s| s.progress.get(&task.kind)).map_or(0.0, |p| p.value)
    }

    pub fn is_video(&self) -> bool {
        self.task().is_some_and(|t| t.kind.starts_with("WATCH_VIDEO"))
    }

    /// Only shown on phones (no desktop task).
    pub fn mobile_only(&self) -> bool {
        self.config.task_config_v2.as_ref().is_some_and(|t| !t.tasks.is_empty() && t.tasks.keys().all(|k| k.ends_with("_ON_MOBILE")))
    }

    pub fn enrolled(&self) -> bool {
        self.user_status.as_ref().is_some_and(|s| s.enrolled_at.is_some())
    }

    pub fn completed(&self) -> bool {
        self.user_status.as_ref().is_some_and(|s| s.completed_at.is_some())
    }

    pub fn claimed(&self) -> bool {
        self.user_status.as_ref().is_some_and(|s| s.claimed_at.is_some())
    }

    /// Progress 0..=1 on the main task.
    pub fn progress(&self) -> f32 {
        let Some(task) = self.task() else { return 0.0 };
        let done = self.user_status.as_ref().and_then(|s| s.progress.get(&task.kind)).map_or(0.0, |p| p.value);
        if task.target == 0 {
            return 0.0;
        }
        (done / task.target as f64).clamp(0.0, 1.0) as f32
    }
}

// ---- Shop ---------------------------------------------------------------------

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Shop {
    pub categories: Vec<ShopCategory>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ShopCategory {
    pub sku_id: Id,
    pub name: String,
    pub summary: String,
    pub hero_banner_url: Option<String>,
    pub hero_logo_url: Option<String>,
    pub catalog_banner_url: Option<String>,
    pub products: Vec<ShopProduct>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ShopProduct {
    pub sku_id: Id,
    pub name: String,
    pub summary: String,
    /// 0 avatar decoration, 1 profile effect, 2 nameplate, 3 profile frame,
    /// 1000 bundle.
    #[serde(rename = "type")]
    pub kind: u32,
    pub items: Vec<ShopItem>,
    /// "0" regular price, "4" with Nitro.
    pub prices: HashMap<String, ShopPrice>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ShopItem {
    #[serde(rename = "type")]
    pub kind: u8,
    pub sku_id: Id,
    pub asset: Option<String>,
    pub label: Option<String>,
    #[serde(rename = "thumbnailPreviewSrc")]
    pub thumbnail: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ShopPrice {
    pub country_prices: CountryPrices,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CountryPrices {
    pub country_code: String,
    pub prices: Vec<Money>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Money {
    pub amount: u64,
    pub currency: String,
    pub exponent: u32,
}

impl Money {
    /// "£8.99", "$7.99", "8.99 PLN".
    pub fn display(&self) -> String {
        // No currency has more than a few decimals; 18 is what fits in a u64.
        let exponent = self.exponent.min(18);
        let div = 10u64.pow(exponent);
        let num = if exponent == 0 {
            self.amount.to_string()
        } else {
            format!("{}.{:0width$}", self.amount / div, self.amount % div, width = exponent as usize)
        };
        match self.currency.to_ascii_lowercase().as_str() {
            "usd" => format!("${num}"),
            "gbp" => format!("£{num}"),
            "eur" => format!("€{num}"),
            "jpy" => format!("¥{num}"),
            "discord_orb" => format!("{num} Orbs"),
            c => format!("{num} {}", c.to_uppercase()),
        }
    }
}

impl ShopProduct {
    fn price(&self, key: &str) -> Option<&Money> {
        self.prices.get(key)?.country_prices.prices.first()
    }

    pub fn regular_price(&self) -> Option<&Money> {
        self.price("0")
    }

    pub fn nitro_price(&self) -> Option<&Money> {
        self.price("4")
    }

    /// Picture to show on the card: decoration, nameplate or effect art.
    pub fn preview(&self) -> Option<(u8, String)> {
        self.items.iter().find_map(|i| i.preview().map(|u| (i.kind, u)))
    }
}

impl ShopItem {
    pub fn preview(&self) -> Option<String> {
        match self.kind {
            0 => self.asset.as_ref().map(|a| format!("{CDN}/avatar-decoration-presets/{a}.png?size=160&passthrough=false")),
            1 => self.thumbnail.clone(),
            2 => self.asset.as_ref().map(|a| {
                let a = if a.ends_with('/') { a.clone() } else { format!("{a}/") };
                format!("{CDN}/assets/collectibles/{a}static.png")
            }),
            _ => None,
        }
    }
}

// ---- Nitro --------------------------------------------------------------------

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Subscription {
    pub id: Id,
    /// 1 Nitro (premium).
    #[serde(rename = "type")]
    pub kind: u8,
    /// 1 active, 2 past due, 3 canceled, 4 ended, 5 inactive, 6 account hold.
    pub status: u8,
    pub current_period_start: Option<String>,
    pub current_period_end: Option<String>,
    pub canceled_at: Option<String>,
    pub created_at: Option<String>,
    pub items: Vec<SubscriptionItem>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SubscriptionItem {
    pub plan_id: Id,
    pub quantity: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_formats_like_discord() {
        let m = Money { amount: 899, currency: "gbp".into(), exponent: 2 };
        assert_eq!(m.display(), "£8.99");
        let m = Money { amount: 3099, currency: "usd".into(), exponent: 2 };
        assert_eq!(m.display(), "$30.99");
        let m = Money { amount: 905, currency: "pln".into(), exponent: 2 };
        assert_eq!(m.display(), "9.05 PLN");
    }

    #[test]
    fn quest_progress_and_task() {
        let q: Quest = serde_json::from_value(serde_json::json!({
            "id": "1",
            "config": { "task_config_v2": { "tasks": {
                "PLAY_ON_DESKTOP": { "type": "PLAY_ON_DESKTOP", "target": 900 },
                "PLAY_ON_XBOX": { "type": "PLAY_ON_XBOX", "target": 900 }
            }, "join_operator": "or" } },
            "user_status": { "enrolled_at": "2026-10-30T15:32:22+00:00", "progress": { "PLAY_ON_DESKTOP": { "value": 450 } } }
        }))
        .unwrap();
        assert_eq!(q.task().unwrap().kind, "PLAY_ON_DESKTOP");
        assert!(q.enrolled() && !q.completed());
        assert!((q.progress() - 0.5).abs() < 1e-6);
        assert!(!q.mobile_only());
    }
}

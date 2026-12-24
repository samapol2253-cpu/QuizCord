//! Port of Vencord's BetterGifPicker: the GIF picker opens on your favourite
//! GIFs instead of the trending page.
//!
//! Vencord's version is one patch to Discord's picker: its `resultType` state
//! starts as `"Favorites"` rather than the trending view. RustCord's picker
//! already has that page (`features::GifPage::Favourites`, with its search,
//! its grid and the star on each tile), so the client only has to start
//! there each time the GIF tab is entered: see `ui::expression::enter_tab`.

use crate::{Plugin, PluginMeta};

pub const ID: &str = "BetterGifPicker";

pub struct BetterGifPicker;

impl Plugin for BetterGifPicker {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: "BetterGifPicker",
            description: "The GIF picker opens on your favourite GIFs instead of the trending page.",
            authors: &["RustCord", "illnoobis"],
            vencord_equivalent: Some("BetterGifPicker"),
            default_enabled: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_matches_spec() {
        let meta = BetterGifPicker.meta();
        assert_eq!(meta.id, "BetterGifPicker");
        assert_eq!(meta.vencord_equivalent, Some("BetterGifPicker"));
        assert!(!meta.default_enabled, "every ported plugin starts off");
        assert!(meta.description.contains("favourite"));
    }
}

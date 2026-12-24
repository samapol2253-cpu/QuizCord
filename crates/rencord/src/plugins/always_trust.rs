//! Port of Vencord's AlwaysTrust: links to other sites open without the
//! "Leaving RustCord" prompt. Off unless switched on, since that prompt is
//! what shows where a link really goes.

use crate::{Plugin, PluginMeta};

pub struct AlwaysTrust;

impl Plugin for AlwaysTrust {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "AlwaysTrust",
            name: "AlwaysTrust",
            description: "Opens links to other sites without the \"Leaving RustCord\" prompt. That prompt shows where a link really goes, so only switch this on if you don't need that.",
            authors: &["RustCord", "p4han"],
            vencord_equivalent: Some("AlwaysTrust"),
            default_enabled: false,
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_switched_on() {
        let meta = AlwaysTrust.meta();
        assert_eq!(meta.id, "AlwaysTrust");
        assert!(!meta.default_enabled);
        let r = crate::Rencord::load(None);
        assert!(r.enabled("AlwaysTrust").is_none(), "a fresh config leaves it off");
    }
}

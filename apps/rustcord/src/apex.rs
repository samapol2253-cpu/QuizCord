//! Discord's "apex" experiments: which variant of each experiment the
//! signed-in account is in. READY brings them (`apex_experiments`), keyed by
//! a murmur3 hash of the experiment's name, and Discord web decides with them
//! what its pages show (the Nitro Home's cards, for one). RustCord reads the
//! same assignments, so it shows what web shows; it never asks for more.

use crate::store::murmur3;
use discord::Id;
use serde_json::Value;
use std::collections::HashMap;

/// Apex units: experiments assigned per account (installations are `2`).
const USER_UNIT: &str = "1";

/// The account's variant per experiment (hash of the name → variant id).
#[derive(Default)]
pub struct Experiments(HashMap<u32, i32>);

impl Experiments {
    /// READY's `apex_experiments`:
    /// `{"assignments": {"1": {"<user id>": {"assignments": [[hash, variant, flags, revision, …], …]}}}}`.
    pub fn from_ready(v: &Value, me: Option<Id>) -> Self {
        let units = &v["assignments"][USER_UNIT];
        let mine = me.and_then(|me| units.get(me.to_string())).or_else(|| units.as_object().and_then(|u| u.values().next()));
        let list = mine.and_then(|m| m["assignments"].as_array()).map(Vec::as_slice).unwrap_or_default();
        let map = list
            .iter()
            .filter_map(|a| {
                // Hashes are unsigned, but take a signed spelling too.
                let hash = a[0].as_u64().map(|h| h as u32).or_else(|| a[0].as_i64().map(|h| h as u32))?;
                Some((hash, i32::try_from(a[1].as_i64()?).ok()?))
            })
            .collect::<HashMap<_, _>>();
        if map.is_empty() && !v.is_null() {
            log::debug!("apex experiments: no assignments for this account");
        }
        Self(map)
    }

    pub fn variant(&self, name: &str) -> Option<i32> {
        self.0.get(&murmur3(name.as_bytes())).copied()
    }

    /// In any variant but the control (0) one: what every experiment RustCord
    /// reads means by "on".
    pub fn on(&self, name: &str) -> bool {
        self.variant(name).is_some_and(|v| v > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_hash_like_discord_web() {
        // As Discord web's ApexExperimentStore keys them (read 2026-12-12).
        assert_eq!(murmur3(b"2026-03-croissant"), 1066661833);
        assert_eq!(murmur3(b"2026-11-norbs"), 3238515534);
        assert_eq!(murmur3(b"2026-09-nitro-file-upload-rollout"), 981354709);
        assert_eq!(murmur3(b"2026-10-nitro-home-badge-directory"), 3989650841);
    }

    #[test]
    fn reads_the_accounts_assignments() {
        let ready = json!({ "assignments": {
            "1": { "42": { "evaluation_id": "x", "assignments": [[1066661833u32, 1, 2, 3, 1, null], [3989650841u32, 0, 2, 1, 0, null]] } },
            "2": { "7": { "assignments": [[3238515534u32, 1, 0, 1, 1, null]] } },
        }});
        let x = Experiments::from_ready(&ready, Some(Id(42)));
        assert!(x.on("2026-03-croissant"));
        assert_eq!(x.variant("2026-10-nitro-home-badge-directory"), Some(0));
        assert!(!x.on("2026-10-nitro-home-badge-directory"));
        // Installation units aren't the account's.
        assert!(!x.on("2026-11-norbs"));
        assert!(!Experiments::from_ready(&Value::Null, None).on("2026-03-croissant"));
    }
}

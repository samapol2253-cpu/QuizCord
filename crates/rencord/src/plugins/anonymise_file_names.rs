//! Port of Vencord's AnonymiseFileNames: files you upload get a new name
//! (random letters, a name of your choice, or the time), keeping their
//! extension and Discord's "SPOILER_" mark.

use crate::{Cx, Plugin, PluginMeta, SettingDef};
use discord::model::OutgoingMessage;
use std::hash::{BuildHasher, Hasher};

pub struct AnonymiseFileNames;

const SPOILER: &str = "SPOILER_";

impl Plugin for AnonymiseFileNames {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "AnonymiseFileNames",
            name: "AnonymiseFileNames",
            description: "Gives the files you upload a new name, so their original names (which can say who or where you are) aren't shared.",
            authors: &["RustCord", "MidnightKingg"],
            vencord_equivalent: Some("AnonymiseFileNames"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::select("method", "Name", "What the files are called instead.", "random", &[("random", "Random letters"), ("consistent", "Always the same name"), ("timestamp", "The time")]),
            SettingDef::number("randomisedLength", "Random name length", "How many letters a random name has.", 7.0, 1.0, 64.0),
            SettingDef::text("consistent", "Same name", "The name every file gets with \"Always the same name\".", "image", false),
        ]
    }

    fn before_send(&mut self, cx: &Cx, msg: &mut OutgoingMessage) -> bool {
        let method = cx.settings.text("method");
        for (i, u) in msg.uploads.iter_mut().enumerate() {
            let stem = match method.as_str() {
                "consistent" => Some(cx.settings.text("consistent")).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "image".into()),
                "timestamp" => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()).to_string(),
                _ => random_name(cx.settings.number("randomisedLength").clamp(1.0, 64.0) as usize, i as u64),
            };
            u.filename = renamed(&u.filename, &stem);
        }
        true
    }
}

/// `name` with its stem replaced by `stem`: the extension and a leading
/// "SPOILER_" stay.
fn renamed(name: &str, stem: &str) -> String {
    let (spoiler, rest) = match name.strip_prefix(SPOILER) {
        Some(rest) => (SPOILER, rest),
        None => ("", name),
    };
    // (".bashrc" has no extension; "a.tar.gz" keeps only ".gz", as Vencord does.)
    let ext = rest.rfind('.').filter(|i| *i > 0).map_or("", |i| &rest[i..]);
    format!("{spoiler}{stem}{ext}")
}

/// `len` random letters and digits.
fn random_name(len: usize, salt: u64) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    // (std's per-instance random hash keys: enough randomness for a file name.)
    let state = std::collections::hash_map::RandomState::new();
    (0..len)
        .map(|i| {
            let mut h = state.build_hasher();
            h.write_u64(salt);
            h.write_usize(i);
            CHARS[(h.finish() % CHARS.len() as u64) as usize] as char
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, SettingValue};
    use discord::model::{Upload, UploadData};

    fn send(method: &str, names: &[&str]) -> Vec<String> {
        let mut values = std::collections::BTreeMap::new();
        values.insert("method".to_string(), SettingValue::Text(method.into()));
        let settings = PluginSettings::new(AnonymiseFileNames.settings(), values);
        let cx = Cx { me: None, settings: &settings };
        let mut msg = OutgoingMessage {
            uploads: names.iter().map(|n| Upload { filename: n.to_string(), description: None, data: UploadData::Memory(std::sync::Arc::from(&b"x"[..])) }).collect(),
            ..Default::default()
        };
        assert!(AnonymiseFileNames.before_send(&cx, &mut msg));
        msg.uploads.into_iter().map(|u| u.filename).collect()
    }

    #[test]
    fn files_are_renamed_keeping_extension_and_spoiler() {
        assert_eq!(send("consistent", &["holiday at home.jpg", "SPOILER_my face.png", "notes"]), ["image.jpg", "SPOILER_image.png", "image"]);
        let random = send("random", &["IMG_2024.jpeg"]);
        assert_eq!(random[0].len(), 7 + ".jpeg".len());
        assert!(random[0].ends_with(".jpeg") && !random[0].contains("IMG"));
        assert!(send("timestamp", &["a.gif"])[0].trim_end_matches(".gif").parse::<u64>().is_ok());
    }
}

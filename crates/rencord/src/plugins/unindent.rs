//! Port of Vencord's Unindent: code blocks you send or edit lose the
//! indentation every line shares (pasted code keeps its shape, without the
//! margin it had in your editor).

use crate::{Cx, Plugin, PluginMeta};
use discord::model::{Id, OutgoingMessage};

pub struct Unindent;

impl Plugin for Unindent {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "Unindent",
            name: "Unindent",
            description: "Removes the indentation every line of a code block shares when you send or edit it.",
            authors: &["RustCord", "MidnightKingg"],
            vencord_equivalent: Some("Unindent"),
            default_enabled: false,
        }
    }

    fn before_send(&mut self, _cx: &Cx, msg: &mut OutgoingMessage) -> bool {
        msg.content = unindent_blocks(&msg.content);
        true
    }

    fn before_edit(&mut self, _cx: &Cx, _channel: Id, content: &mut String) -> bool {
        *content = unindent_blocks(content);
        true
    }
}

/// Every ```fenced``` block of `text` without its shared indentation.
pub fn unindent_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let after = &rest[open + 3..];
        let Some(close) = after.find("```") else { break };
        out.push_str(&rest[..open + 3]);
        out.push_str(&dedent(&after[..close]));
        out.push_str("```");
        rest = &after[close + 3..];
    }
    out.push_str(rest);
    out
}

/// A block's inside (its language line kept) without the shared indentation.
fn dedent(block: &str) -> String {
    let (head, body) = match block.split_once('\n') {
        Some((h, b)) => (Some(h), b),
        None => (None, block),
    };
    let indent = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let shared = body.lines().filter(|l| !l.trim().is_empty()).map(indent).min().unwrap_or(0);
    let body: Vec<&str> = body.split('\n').map(|l| if l.trim().is_empty() { l.trim_start_matches([' ', '\t']) } else { &l[shared..] }).collect();
    match head {
        Some(h) => format!("{h}\n{}", body.join("\n")),
        None => body.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_lose_their_shared_indentation() {
        let sent = "look:\n```rs\n    fn main() {\n        go();\n    }\n```\nok";
        assert_eq!(unindent_blocks(sent), "look:\n```rs\nfn main() {\n    go();\n}\n```\nok");
        assert_eq!(unindent_blocks("```\n\ta\n\t\tb\n```"), "```\na\n\tb\n```");
        assert_eq!(unindent_blocks("no code here"), "no code here");
        assert_eq!(unindent_blocks("``` unclosed\n   x"), "``` unclosed\n   x");
    }
}

//! Parser for the MCCS capabilities string a monitor returns over DDC/CI.
//!
//! The string is a sequence of `name(content)` groups, usually wrapped in one
//! more pair of parentheses:
//!
//! ```text
//! (prot(monitor)type(lcd)model(X)cmds(01 02)vcp(10 12 60(11 12 0F))mccs_ver(2.1))
//! ```
//!
//! Monitors get this wrong in many small ways (missing closing parentheses,
//! stray whitespace, unknown groups), so the parser never fails: it returns
//! whatever it could understand.

use std::collections::BTreeMap;

/// Groups nested deeper than this are flattened into their parent. Real
/// strings nest three levels; the limit only bounds hostile input.
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub protocol: Option<String>,
    pub display_type: Option<String>,
    pub model: Option<String>,
    pub mccs_version: Option<String>,
    /// DDC/CI command codes from the `cmds` group.
    pub commands: Vec<u8>,
    /// Supported VCP codes. The value list is empty for continuous features
    /// and for features whose values the monitor does not enumerate.
    pub vcp: BTreeMap<u8, Vec<u16>>,
}

impl Capabilities {
    pub fn parse(raw: &str) -> Self {
        let mut items = parse_tree(raw);
        // Most monitors wrap the whole string in one extra pair of parentheses.
        while items.len() == 1 && items[0].text.is_empty() {
            match items.pop().and_then(|item| item.children) {
                Some(children) => items = children,
                None => break,
            }
        }

        let mut caps = Capabilities::default();
        for item in items {
            let Some(children) = item.children else {
                continue;
            };
            match item.text.to_ascii_lowercase().as_str() {
                "prot" => caps.protocol = joined(&children),
                "type" => caps.display_type = joined(&children),
                "model" => caps.model = joined(&children),
                "mccs_ver" => caps.mccs_version = joined(&children),
                "cmds" => {
                    caps.commands = children.iter().filter_map(|c| hex(&c.text, 2)).collect();
                }
                "vcp" => {
                    for child in &children {
                        let Some(code) = hex(&child.text, 2) else {
                            continue;
                        };
                        let values = caps.vcp.entry(code).or_default();
                        for value in child.children.iter().flatten() {
                            if let Some(value) = hex(&value.text, 4)
                                && !values.contains(&value)
                            {
                                values.push(value);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        caps
    }

    pub fn supports(&self, code: u8) -> bool {
        self.vcp.contains_key(&code)
    }

    /// Values the monitor lists for a code, in the monitor's order.
    pub fn values(&self, code: u8) -> &[u16] {
        self.vcp.get(&code).map_or(&[], Vec::as_slice)
    }

    /// True when the string named no VCP codes at all.
    pub fn is_empty(&self) -> bool {
        self.vcp.is_empty()
    }
}

/// A word, optionally followed by a parenthesised group. A group without a
/// preceding word has an empty `text`.
#[derive(Debug)]
struct Item {
    text: String,
    children: Option<Vec<Item>>,
}

fn parse_tree(raw: &str) -> Vec<Item> {
    let mut stack: Vec<Vec<Item>> = vec![Vec::new()];
    // Opening parentheses that were not given a level because of MAX_DEPTH.
    let mut flattened = 0usize;
    let mut chars = raw.chars().peekable();

    while let Some(&c) = chars.peek() {
        if is_separator(c) {
            chars.next();
        } else if c == '(' {
            chars.next();
            if stack.len() > MAX_DEPTH {
                flattened += 1;
            } else {
                stack.push(Vec::new());
            }
        } else if c == ')' {
            chars.next();
            if flattened > 0 {
                flattened -= 1;
            } else {
                close_group(&mut stack);
            }
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if is_separator(c) || c == '(' || c == ')' {
                    break;
                }
                word.push(c);
                chars.next();
            }
            if let Some(top) = stack.last_mut() {
                top.push(Item {
                    text: word,
                    children: None,
                });
            }
        }
    }

    // Close whatever the monitor forgot to close.
    while stack.len() > 1 {
        close_group(&mut stack);
    }
    stack.pop().unwrap_or_default()
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || c.is_control()
}

/// Pops the innermost group and attaches it to the word before it. A stray
/// closing parenthesis at the top level is ignored.
fn close_group(stack: &mut Vec<Vec<Item>>) {
    if stack.len() < 2 {
        return;
    }
    let Some(children) = stack.pop() else {
        return;
    };
    let Some(parent) = stack.last_mut() else {
        return;
    };
    match parent.last_mut() {
        Some(last) if last.children.is_none() => last.children = Some(children),
        _ => parent.push(Item {
            text: String::new(),
            children: Some(children),
        }),
    }
}

fn joined(items: &[Item]) -> Option<String> {
    let words: Vec<&str> = items
        .iter()
        .map(|item| item.text.as_str())
        .filter(|text| !text.is_empty())
        .collect();
    if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    }
}

/// Parses a bare hexadecimal number of at most `max_digits` digits.
fn hex<T: TryFrom<u32>>(text: &str, max_digits: usize) -> Option<T> {
    if text.is_empty() || text.len() > max_digits || !text.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16)
        .ok()
        .and_then(|number| T::try_from(number).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::LG_CAPABILITIES;

    #[test]
    fn parses_a_real_string() {
        let caps = Capabilities::parse(LG_CAPABILITIES);
        assert_eq!(caps.protocol.as_deref(), Some("monitor"));
        assert_eq!(caps.display_type.as_deref(), Some("lcd"));
        assert_eq!(caps.model.as_deref(), Some("WK95U"));
        assert_eq!(caps.mccs_version.as_deref(), Some("2.1"));
        assert_eq!(caps.commands, [0x01, 0x02, 0x03, 0x0C, 0xE3, 0xF3]);
        assert_eq!(caps.vcp.len(), 47);
        assert!(caps.supports(0x10));
        assert!(caps.supports(0x62));
        assert!(caps.supports(0x8D));
        assert!(!caps.supports(0x00));
        assert_eq!(caps.values(0x10), []);
        assert_eq!(caps.values(0x60), [0x11, 0x12, 0x0F, 0x10]);
        assert_eq!(caps.values(0x14), [0x05, 0x08, 0x0B]);
        assert_eq!(caps.values(0xF5), [1, 2, 3, 4]);
        assert_eq!(caps.values(0x15).len(), 16);
        assert_eq!(caps.values(0xFE), [0, 1, 2]);
    }

    #[test]
    fn outer_parentheses_are_optional() {
        let caps = Capabilities::parse("prot(monitor)vcp(10 60(0F 11))");
        assert_eq!(caps.protocol.as_deref(), Some("monitor"));
        assert_eq!(caps.values(0x60), [0x0F, 0x11]);
        assert!(caps.supports(0x10));
    }

    #[test]
    fn missing_closing_parentheses_are_tolerated() {
        let caps = Capabilities::parse("(prot(monitor)vcp(10 12 60(0F 11");
        assert_eq!(caps.values(0x60), [0x0F, 0x11]);
        assert!(caps.supports(0x12));
    }

    #[test]
    fn stray_closing_parentheses_are_ignored() {
        let caps = Capabilities::parse(")vcp(10))) model(A)");
        assert!(caps.supports(0x10));
        assert_eq!(caps.model.as_deref(), Some("A"));
    }

    #[test]
    fn whitespace_and_case_do_not_matter() {
        let caps = Capabilities::parse(" ( VCP ( 10\t62  60 ( 0f 1B ) ) MCCS_VER( 2.2 ) ) \0");
        assert!(caps.supports(0x62));
        assert_eq!(caps.values(0x60), [0x0F, 0x1B]);
        assert_eq!(caps.mccs_version.as_deref(), Some("2.2"));
    }

    #[test]
    fn model_may_contain_spaces() {
        let caps = Capabilities::parse("(model(DELL U2720Q)vcp(10))");
        assert_eq!(caps.model.as_deref(), Some("DELL U2720Q"));
    }

    #[test]
    fn repeated_codes_and_values_are_merged() {
        let caps = Capabilities::parse("vcp(60(11 12) 60(12 0F) 10 10)");
        assert_eq!(caps.values(0x60), [0x11, 0x12, 0x0F]);
        assert_eq!(caps.vcp.len(), 2);
    }

    #[test]
    fn junk_yields_empty_capabilities() {
        for raw in [
            "",
            "   ",
            "()",
            "((()))",
            "hello world",
            "vcp",
            "vcp()",
            "vcp(zz 123 +1)",
        ] {
            let caps = Capabilities::parse(raw);
            assert!(caps.is_empty(), "{raw:?}");
        }
    }

    #[test]
    fn values_longer_than_a_byte_are_kept() {
        let caps = Capabilities::parse("vcp(E7(FF01 FF02 12345))");
        assert_eq!(caps.values(0xE7), [0xFF01, 0xFF02]);
    }

    #[test]
    fn hostile_nesting_does_not_overflow_the_stack() {
        let raw = format!(
            "vcp(10 {}60{} 12)",
            "(".repeat(200_000),
            ")".repeat(200_000)
        );
        let caps = Capabilities::parse(&raw);
        assert!(caps.supports(0x10));
        assert!(caps.supports(0x12));

        let unbalanced = "(".repeat(200_000);
        assert!(Capabilities::parse(&unbalanced).is_empty());
    }
}

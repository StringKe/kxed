//! 把解析出的语法子集写成 `regex` crate 的源码。字符类按浏览器 `v` 模式的语义逐条展开，
//! 不借用 `regex` 自己的 `\d \w \s .`：两者的 Unicode 取值范围与 ECMAScript 不同。

use super::{ClassItem, Node};

/// ECMAScript `\s`：WhiteSpace 加 LineTerminator。
const SPACE: &str = "\\t-\\r \\x{A0}\\x{1680}\\x{2000}-\\x{200A}\\x{2028}\\x{2029}\\x{202F}\\x{205F}\\x{3000}\\x{FEFF}";

/// ECMAScript 不带 `s` flag 的 `.`：除四个行终止符外的任意码位。
const ANY: &str = "[^\\n\\r\\x{2028}\\x{2029}]";

pub(super) fn alternation(alternatives: &[Vec<Node>]) -> String {
    alternatives
        .iter()
        .map(|sequence| sequence.iter().map(source).collect::<String>())
        .collect::<Vec<_>>()
        .join("|")
}

fn source(node: &Node) -> String {
    match node {
        Node::Literal(character) => regex::escape(&character.to_string()),
        Node::Any => ANY.to_string(),
        Node::Class { negated, items } => {
            let negation = if *negated { "^" } else { "" };
            let items: String = items.iter().map(class_item).collect();
            format!("[{negation}{items}]")
        }
        Node::Group(alternatives) => format!("(?:{})", alternation(alternatives)),
        Node::Repeat {
            node: atom,
            min,
            max,
        } => {
            let bounds = match max {
                Some(max) => format!("{{{min},{max}}}"),
                None => format!("{{{min},}}"),
            };
            format!("{}{bounds}", source(atom))
        }
    }
}

fn class_item(item: &ClassItem) -> String {
    match item {
        ClassItem::Single(character) => regex::escape(&character.to_string()),
        ClassItem::Range(start, end) => format!(
            "{}-{}",
            regex::escape(&start.to_string()),
            regex::escape(&end.to_string())
        ),
        ClassItem::Digit => "0-9".to_string(),
        ClassItem::Word => "0-9A-Za-z_".to_string(),
        ClassItem::Space => SPACE.to_string(),
    }
}

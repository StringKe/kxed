//! 从已校验的文档里读内容：空白判定、纯文本、字数、图片 token 与链接目标。

use super::node::{Block, Inline, LinkRef};
use super::{RichTextDoc, RichTextRules};
use serde_json::Value;

/// 文档顺序上的一段内容。
enum Piece<'a> {
    /// 一个文字块（段落、标题、代码块）的开头。
    Block,
    Text(&'a str, Option<&'a LinkRef>),
    Break,
    Image {
        token: &'a str,
        alt: &'a str,
    },
}

fn walk<'a>(blocks: &'a [Block], visit: &mut impl FnMut(Piece<'a>)) {
    for block in blocks {
        match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                visit(Piece::Block);
                for inline in content {
                    visit(match inline {
                        Inline::Text { text, marks } => Piece::Text(text, marks.link.as_ref()),
                        Inline::HardBreak => Piece::Break,
                    });
                }
            }
            Block::Code(text) => {
                visit(Piece::Block);
                visit(Piece::Text(text, None));
            }
            Block::Blockquote(content) => walk(content, visit),
            Block::BulletList(items) | Block::OrderedList { items, .. } => {
                for item in items {
                    walk(item, visit);
                }
            }
            Block::Image { token, alt, .. } => visit(Piece::Image { token, alt }),
            Block::Table(rows) => {
                for cell in rows.iter().flatten() {
                    walk(&cell.content, visit);
                }
            }
        }
    }
}

/// 空白字符的定义与浏览器端一致：Unicode White_Space 加 U+FEFF。
fn is_space(glyph: char) -> bool {
    glyph.is_whitespace() || glyph == '\u{feff}'
}

impl RichTextDoc {
    /// 没有图片，且全部文字都是空白（White_Space 加 U+FEFF）。
    pub fn is_blank(&self) -> bool {
        let mut blank = true;
        walk(&self.blocks, &mut |piece| match piece {
            Piece::Text(text, _) => blank &= text.chars().all(is_space),
            Piece::Image { .. } => blank = false,
            Piece::Block | Piece::Break => {}
        });
        blank
    }

    /// 纯文本：块之间与 hardBreak 处是 `\n`，图片贡献它的 alt（为空就跳过）。
    pub fn plain_text(&self) -> String {
        let mut text = String::new();
        let mut first = true;
        walk(&self.blocks, &mut |piece| {
            let starts_block = match piece {
                Piece::Block => true,
                Piece::Image { alt, .. } => !alt.is_empty(),
                Piece::Text(..) | Piece::Break => false,
            };
            if starts_block && !std::mem::take(&mut first) {
                text.push('\n');
            }
            match piece {
                Piece::Text(part, _) => text.push_str(part),
                Piece::Break => text.push('\n'),
                Piece::Image { alt, .. } => text.push_str(alt),
                Piece::Block => {}
            }
        });
        text
    }

    /// 文字节点的 Unicode 标量个数，不含 alt 与块分隔。
    pub fn char_count(&self) -> usize {
        let mut count = 0;
        walk(&self.blocks, &mut |piece| {
            if let Piece::Text(text, _) = piece {
                count += text.chars().count();
            }
        });
        count
    }

    /// 图片 token，文档顺序，不去重。
    pub fn image_tokens(&self) -> Vec<&str> {
        let mut tokens = Vec::new();
        walk(&self.blocks, &mut |piece| {
            if let Piece::Image { token, .. } = piece {
                tokens.push(token);
            }
        });
        tokens
    }

    /// 链接标记的 target，文档顺序，不去重。
    pub fn link_targets(&self) -> Vec<&str> {
        let mut targets = Vec::new();
        walk(&self.blocks, &mut |piece| {
            if let Piece::Text(_, Some(LinkRef::Target(target))) = piece {
                targets.push(target.as_str());
            }
        });
        targets
    }
}

/// 没经过解析的取值是不是一份空白文档。字段在校验与脱水前用它把非 null 的空白文档当成空值；
/// 取值来自浏览器，递归封顶在解析器的深度上限，超深的按不空白交给解析器去拒绝。
pub(crate) fn blank_value(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("doc") && blank_node(value, 1)
}

/// 可能算空白的节点类型，浏览器端的 `isBlank` 用同一张名单。图片与名单外的类型都算有内容：
/// 归成空值会绕过解析器，不认识的存量内容就被悄悄清掉了。
const BLANKABLE: [&str; 14] = [
    "doc",
    "paragraph",
    "heading",
    "blockquote",
    "codeBlock",
    "bulletList",
    "orderedList",
    "listItem",
    "table",
    "tableRow",
    "tableHeader",
    "tableCell",
    "text",
    "hardBreak",
];

fn blank_node(node: &Value, depth: usize) -> bool {
    let Some(node) = node
        .as_object()
        .filter(|_| depth <= RichTextRules::MAX_DEPTH)
    else {
        return false;
    };
    let blankable = node
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| BLANKABLE.contains(&kind));
    if !blankable {
        return false;
    }
    let blank_text = match node.get("text") {
        None => true,
        Some(Value::String(text)) => text.chars().all(is_space),
        Some(_) => false,
    };
    let blank_content = match node.get("content") {
        None => true,
        Some(Value::Array(items)) => items.iter().all(|item| blank_node(item, depth + 1)),
        Some(_) => false,
    };
    blank_text && blank_content
}

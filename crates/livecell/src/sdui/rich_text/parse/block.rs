//! 块级节点：段落、标题、引用、代码块、两种列表、图片，以及只能在最外层的表格。

use super::{Kind, Object, Parsed, Parser, Tool, NODE_KEYS};
use crate::sdui::rich_text::node::Block;
use serde_json::Value;

/// 能出现在 `doc`、引用与列表项里的节点；被工具放开与否在 `open` 里已经判过。
#[rustfmt::skip]
const BLOCK_KINDS: &[&str] = &["paragraph", "heading", "blockquote", "codeBlock", "bulletList", "orderedList", "image"];
/// `doc` 的子节点所在的层，表格只能在这一层。
const TOP_DEPTH: usize = 2;
const MAX_ALT_CHARS: usize = 512;
const MAX_LIST_START: u64 = 99_999;
const MAX_IMAGE_SIDE: u64 = 65_535;

impl Parser<'_> {
    pub(super) fn block(&mut self, value: &Value, depth: usize) -> Parsed<Block> {
        let (node, kind) = self.open(value, depth)?;
        let top_table = kind == "table" && depth == TOP_DEPTH;
        if !top_table && !BLOCK_KINDS.contains(&kind) {
            return Err(self.fail(Kind::InvalidContent));
        }
        self.keys(node, NODE_KEYS)?;
        let below = depth + 1;
        match kind {
            "paragraph" => {
                let (_, layout) = self.layout_attrs(node, &[])?;
                Ok(Block::Paragraph {
                    layout,
                    content: self.children(node, below, Self::inline)?,
                })
            }
            "heading" => {
                let (attrs, layout) = self.layout_attrs(node, &["level"])?;
                let (level, tool) =
                    self.required(attrs, "level", |level| match level.as_u64() {
                        Some(2) => Some((2, Tool::Heading2)),
                        Some(3) => Some((3, Tool::Heading3)),
                        _ => None,
                    })?;
                if !self.rules.allows(tool) {
                    return Err(self.fail(Kind::UnknownNode));
                }
                Ok(Block::Heading {
                    level,
                    layout,
                    content: self.children(node, below, Self::inline)?,
                })
            }
            "blockquote" => {
                self.attrs(node, &[])?;
                let content = self.children(node, below, Self::block)?;
                self.filled(content).map(Block::Blockquote)
            }
            "codeBlock" => {
                self.attrs(node, &[])?;
                let text = self.children(node, below, Self::code_text)?;
                Ok(Block::Code(text.concat()))
            }
            "bulletList" => {
                self.attrs(node, &[])?;
                let items = self.children(node, below, Self::item)?;
                self.filled(items).map(Block::BulletList)
            }
            "orderedList" => {
                let attrs = self.attrs(node, &["start"])?;
                let start = self.attr(attrs, "start", |start| within(start, MAX_LIST_START))?;
                let items = self.children(node, below, Self::item)?;
                Ok(Block::OrderedList {
                    start: start.unwrap_or(1),
                    items: self.filled(items)?,
                })
            }
            "table" => self.table(node, depth),
            _ => self.image(node),
        }
    }

    fn image(&mut self, node: &Object) -> Parsed<Block> {
        self.leaf(node)?;
        let attrs = self.attrs(node, &["token", "alt", "width", "height"])?;
        let side = |side: &Value| within::<u16>(side, MAX_IMAGE_SIDE);
        let token = self.required(attrs, "token", |token| {
            token
                .as_str()
                .filter(|token| crate::upload::safe_token(token))
        })?;
        let alt = self.required(attrs, "alt", |alt| {
            alt.as_str()
                .filter(|alt| alt.chars().count() <= MAX_ALT_CHARS)
        })?;
        Ok(Block::Image {
            token: token.to_owned(),
            alt: alt.to_owned(),
            width: self.required(attrs, "width", side)?,
            height: self.required(attrs, "height", side)?,
        })
    }

    fn item(&mut self, value: &Value, depth: usize) -> Parsed<Vec<Block>> {
        let (node, kind) = self.open(value, depth)?;
        if kind != "listItem" {
            return Err(self.fail(Kind::InvalidContent));
        }
        self.keys(node, NODE_KEYS)?;
        self.attrs(node, &[])?;
        let blocks = self.children(node, depth + 1, Self::block)?;
        if matches!(blocks.first(), Some(Block::Paragraph { .. })) {
            Ok(blocks)
        } else {
            Err(self.fail_in("content", Kind::InvalidContent))
        }
    }

    /// 至少要有一个子节点的容器：引用、两种列表，以及表格的行与格子。
    pub(super) fn filled<T>(&self, items: Vec<T>) -> Parsed<Vec<T>> {
        if items.is_empty() {
            Err(self.fail_in("content", Kind::InvalidContent))
        } else {
            Ok(items)
        }
    }
}

/// 1 到 `max` 的整数；小数与负数在 JSON 里不是无符号整数，一并落空。
fn within<T: TryFrom<u64>>(value: &Value, max: u64) -> Option<T> {
    let value = value.as_u64().filter(|value| (1..=max).contains(value))?;
    T::try_from(value).ok()
}

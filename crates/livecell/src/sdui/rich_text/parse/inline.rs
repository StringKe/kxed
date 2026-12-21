//! 行内节点与标记：文字、换行，以及加粗、斜体、下划线、删除线、文字样式与链接。

use super::{Kind, Object, Parsed, Parser, Tool, NODE_KEYS};
use crate::sdui::rich_text::node::{Inline, LinkRef, Marks};
use serde_json::Value;

const TEXT_KEYS: &[&str] = &["type", "attrs", "content", "text", "marks"];
const MARK_KEYS: &[&str] = &["type", "attrs"];
const MAX_TARGET_BYTES: usize = 255;

impl Parser<'_> {
    pub(super) fn inline(&mut self, value: &Value, depth: usize) -> Parsed<Inline> {
        let (node, kind) = self.open(value, depth)?;
        match kind {
            "text" => {
                let text = self.text(node)?;
                let marks = match node.get("marks") {
                    Some(marks) => self.at("marks", |parser| parser.marks(marks))?,
                    None => Marks::default(),
                };
                Ok(Inline::Text { text, marks })
            }
            "hardBreak" => {
                self.keys(node, NODE_KEYS)?;
                self.attrs(node, &[])?;
                self.leaf(node)?;
                Ok(Inline::HardBreak)
            }
            _ => Err(self.fail(Kind::InvalidContent)),
        }
    }

    /// 代码块里的文字不带标记。
    pub(super) fn code_text(&mut self, value: &Value, depth: usize) -> Parsed<String> {
        let (node, kind) = self.open(value, depth)?;
        if kind != "text" {
            return Err(self.fail(Kind::InvalidContent));
        }
        let text = self.text(node)?;
        match node.get("marks") {
            None => Ok(text),
            Some(Value::Array(marks)) if marks.is_empty() => Ok(text),
            Some(_) => Err(self.fail_in("marks", Kind::InvalidContent)),
        }
    }

    fn text(&mut self, node: &Object) -> Parsed<String> {
        self.keys(node, TEXT_KEYS)?;
        self.attrs(node, &[])?;
        self.leaf(node)?;
        match node.get("text").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => Ok(text.to_owned()),
            _ => Err(self.fail_in("text", Kind::InvalidContent)),
        }
    }

    fn marks(&mut self, value: &Value) -> Parsed<Marks> {
        let items = value
            .as_array()
            .ok_or_else(|| self.fail(Kind::InvalidContent))?;
        let mut marks = Marks::default();
        for (index, item) in items.iter().enumerate() {
            self.at(index, |parser| parser.mark(item, &mut marks))?;
        }
        Ok(marks)
    }

    /// 同种标记出现第二次就拒绝：规范形态里每种标记至多一个。
    fn mark(&mut self, value: &Value, marks: &mut Marks) -> Parsed<()> {
        let malformed = || self.fail(Kind::InvalidContent);
        let mark = value.as_object().ok_or_else(malformed)?;
        let kind = mark
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let tools: &[Tool] = match kind {
            "bold" => &[Tool::Bold],
            "italic" => &[Tool::Italic],
            "underline" => &[Tool::Underline],
            "strike" => &[Tool::Strike],
            "textStyle" => &[Tool::TextColor, Tool::Highlight, Tool::FontSize],
            "link" => &[Tool::Link],
            _ => &[],
        };
        if !tools.iter().any(|tool| self.rules.allows(*tool)) {
            return Err(self.fail(Kind::UnknownMark));
        }
        self.keys(mark, MARK_KEYS)?;
        let repeated = match kind {
            "link" => {
                let attrs = self.attrs(mark, &["href", "target"])?;
                marks.link.replace(self.link(attrs)?).is_some()
            }
            "textStyle" => marks.style.replace(self.text_style(mark)?).is_some(),
            _ => {
                self.attrs(mark, &[])?;
                let flag = match kind {
                    "bold" => &mut marks.bold,
                    "italic" => &mut marks.italic,
                    "underline" => &mut marks.underline,
                    _ => &mut marks.strike,
                };
                std::mem::replace(flag, true)
            }
        };
        if repeated {
            Err(self.fail(Kind::InvalidContent))
        } else {
            Ok(())
        }
    }

    /// 链接恰好带 `href` 与 `target` 之一。目标是否在字段声明的选项里由字段规则核对，这里只看形状。
    fn link(&self, attrs: Option<&Object>) -> Parsed<LinkRef> {
        let href = self.attr(attrs, "href", |href| {
            href.as_str().filter(|href| self.rules.accepts_href(href))
        })?;
        let target = self.attr(attrs, "target", |target| {
            target.as_str().filter(|target| {
                (1..=MAX_TARGET_BYTES).contains(&target.len())
                    && !target.chars().any(char::is_control)
            })
        })?;
        match (href, target) {
            (Some(href), None) => Ok(LinkRef::Href(href.to_owned())),
            (None, Some(target)) => Ok(LinkRef::Target(target.to_owned())),
            (None, None) => Err(self.fail_in("attrs", Kind::MissingAttribute)),
            (Some(_), Some(_)) => Err(self.fail_in("attrs", Kind::InvalidAttribute)),
        }
    }
}

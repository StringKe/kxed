//! 档位属性：段落与标题的对齐、行距，以及文字样式标记。工具没放开的属性按表外的键拒绝，表外的档位名按取值不合规拒绝。

use super::{Kind, Object, Parsed, Parser, Tool};
use crate::sdui::rich_text::node::{Layout, TextStyle};
use crate::sdui::rich_text::{COLORS, LINE_HEIGHTS, SIZES};
use serde_json::Value;

const ALIGNMENTS: [(Tool, &str); 4] = [
    (Tool::AlignLeft, "left"),
    (Tool::AlignCenter, "center"),
    (Tool::AlignRight, "right"),
    (Tool::AlignJustify, "justify"),
];

impl Parser<'_> {
    /// 段落与标题的 `attrs`：排版属性，加上标题自己的 `own`。
    pub(super) fn layout_attrs<'v>(
        &mut self,
        node: &'v Object,
        own: &[&str],
    ) -> Parsed<(Option<&'v Object>, Layout)> {
        let rules = self.rules;
        let align = |name: &str| {
            let (_, value) = ALIGNMENTS
                .into_iter()
                .find(|(tool, value)| *value == name && rules.allows(*tool))?;
            Some(value)
        };
        let mut allowed = own.to_vec();
        if ALIGNMENTS.iter().any(|(tool, _)| rules.allows(*tool)) {
            allowed.push("textAlign");
        }
        if rules.allows(Tool::LineHeight) {
            allowed.push("lineHeight");
        }
        let attrs = self.attrs(node, &allowed)?;
        let layout = Layout {
            align: self.attr(attrs, "textAlign", |value| value.as_str().and_then(align))?,
            line_height: self.attr(attrs, "lineHeight", |value| listed(value, LINE_HEIGHTS))?,
        };
        Ok((attrs, layout))
    }

    pub(super) fn text_style(&mut self, mark: &Object) -> Parsed<TextStyle> {
        let allowed: Vec<&str> = [
            (Tool::TextColor, "color"),
            (Tool::Highlight, "background"),
            (Tool::FontSize, "size"),
        ]
        .into_iter()
        .filter(|(tool, _)| self.rules.allows(*tool))
        .map(|(_, key)| key)
        .collect();
        let attrs = self.attrs(mark, &allowed)?;
        if attrs.is_none_or(Object::is_empty) {
            return Err(self.fail_in("attrs", Kind::MissingAttribute));
        }
        Ok(TextStyle {
            color: self.attr(attrs, "color", |value| listed(value, COLORS))?,
            background: self.attr(attrs, "background", |value| listed(value, COLORS))?,
            size: self.attr(attrs, "size", |value| listed(value, SIZES))?,
        })
    }
}

fn listed(value: &Value, names: &[&'static str]) -> Option<&'static str> {
    let value = value.as_str()?;
    names.iter().copied().find(|name| *name == value)
}

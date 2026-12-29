//! 标签列表列：将字符串数组或分隔串渲染为多标签胶囊，替代业务侧手拼 HTML。

use super::TableColumn;
use super::badge::BADGE;
use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use crate::sdui::display::{display_style, render_empty};
use crate::sdui::schema::{ClosureCtx, Color, ElementKind};
use crate::sdui::value::cell_text;
use crate::sdui::{Assets, AttrBag, AttrBagExt, Lazy, RenderSink};
use serde_json::Value;
use std::collections::HashMap;

/// 多标签胶囊列：支持 JSON 字符串数组、布尔/标量数组或按分隔符（默认 `,`）拆分的字符串，超出上限时自动折叠为 `+N`。
pub struct TagListColumn {
    column: Column,
    separator: String,
    limit: Option<usize>,
    colors: HashMap<String, Color>,
}

impl TagListColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.assets = Assets::default().styles([column_style(), display_style()]);
        Self {
            column,
            separator: ",".to_string(),
            limit: None,
            colors: HashMap::new(),
        }
    }

    /// 设置字符串取值的拆分分隔符（默认 `","`）。传空串时不拆分，整个非空串作为单个标签。
    pub fn separator(mut self, separator: impl Into<String>) -> Self {
        self.separator = separator.into();
        self
    }

    /// 最多展示 `max` 个标签胶囊，剩余项折叠为 `+N`。
    pub fn max_tags(mut self, max: usize) -> Self {
        self.limit = Some(max);
        self
    }

    /// 为指定标签值绑定语义色；未命中的标签继承列级 `color` 或默认样式。
    pub fn color_for(mut self, value: impl Into<String>, color: Color) -> Self {
        self.colors.insert(value.into(), color);
        self
    }

    fn resolve_tags(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Vec<String> {
        match value {
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| item_text(Some(item), ctx))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            Some(Value::String(text)) => {
                if self.separator.is_empty() {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        Vec::new()
                    } else {
                        vec![trimmed.to_string()]
                    }
                } else {
                    text.split(&self.separator)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                }
            }
            other => {
                let text = item_text(other, ctx);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    Vec::new()
                } else {
                    vec![trimmed.to_string()]
                }
            }
        }
    }
}

fn item_text(value: Option<&Value>, ctx: &ClosureCtx<'_>) -> String {
    match value {
        Some(Value::Bool(flag)) => ctx.sdui(if *flag { "sdui-yes" } else { "sdui-no" }),
        other => cell_text(other),
    }
}

impl TableColumn for TagListColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let tags = self.resolve_tags(cell.value(), cell.ctx());
        if tags.is_empty() {
            if cell.render_empty_link("", sink) {
                return;
            }
            let placeholder = cell.column().placeholder.get(cell.ctx());
            render_empty(placeholder.as_str(), sink);
            return;
        }
        let shown = self.limit.unwrap_or(tags.len()).min(tags.len());
        let overflow = tags.len().saturating_sub(shown);
        let folded = (overflow > 0).then(|| format!("+{overflow}"));
        let overflow_title = (overflow > 0).then(|| tags[shown..].join(", "));

        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                sink.buf.push_static("<span class=\"kxed-table-tag-list\">");
                for tag in &tags[..shown] {
                    let mut attrs = AttrBag::new().class(BADGE).data("variant", "light");
                    if let Some(color) = self.colors.get(tag) {
                        attrs = attrs.class(color.class());
                    }
                    let text = tag.as_str();
                    sink.render(crate::view! {
                        <span ..&attrs>{text}</span>
                    });
                }
                if let Some(folded) = &folded {
                    let mut attrs = AttrBag::new()
                        .class(BADGE)
                        .data("variant", "light")
                        .data("kxed-tag-overflow", "true");
                    if let Some(title) = &overflow_title {
                        attrs = attrs.attr("title", title);
                    }
                    let text = folded.as_str();
                    sink.render(crate::view! {
                        <span ..&attrs>{text}</span>
                    });
                }
                sink.buf.push_static("</span>");
            }),
            sink,
        );
    }
}

column_builders!(TagListColumn);
column_link_builders!(TagListColumn);

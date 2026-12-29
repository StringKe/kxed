use crate::i18n::Locale;
use crate::sdui::actions::CopyButton;
use crate::sdui::infolist::write_row_title;
use crate::sdui::table::column::{render_bool_badge, render_empty_cell};
use crate::sdui::{ClosureCtx, RecordLink, RenderSink, Size};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableWidgetAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TableWidgetAlign {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

type TextFormatter = Arc<dyn Fn(&Value) -> String + Send + Sync>;
type HtmlFormatter = Arc<dyn Fn(&Value, &mut RenderSink<'_>) + Send + Sync>;
type RowHtmlRenderer = Arc<dyn Fn(&Value, &Locale, &mut RenderSink<'_>) + Send + Sync>;

#[derive(Clone)]
enum CellRenderer {
    Text(TextFormatter),
    Html(HtmlFormatter),
    RowHtml(RowHtmlRenderer),
}

/// `TableWidget` 的一列声明，支持纯文本格式化及安全富文本单元格直写 `RenderSink`。
#[derive(Clone)]
pub struct TableWidgetColumn {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) align: TableWidgetAlign,
    pub(super) record_title: bool,
    renderer: Option<CellRenderer>,
    copyable: bool,
}

impl TableWidgetColumn {
    pub fn make(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            align: TableWidgetAlign::Left,
            record_title: false,
            renderer: None,
            copyable: false,
        }
    }

    /// 本列做主列：整行链接落在这里；没有列标它时取第一列。与表格列的 `record_title` 同义。
    pub fn record_title(mut self) -> Self {
        self.record_title = true;
        self
    }

    pub fn align(mut self, align: TableWidgetAlign) -> Self {
        self.align = align;
        self
    }

    pub fn align_center(self) -> Self {
        self.align(TableWidgetAlign::Center)
    }

    pub fn align_right(self) -> Self {
        self.align(TableWidgetAlign::Right)
    }

    pub fn format(mut self, formatter: impl Fn(&Value) -> String + Send + Sync + 'static) -> Self {
        self.renderer = Some(CellRenderer::Text(Arc::new(formatter)));
        self
    }

    /// 按当前单元格值向 `RenderSink` 渲染富文本（如 Badge、Link、图标组合）。
    pub fn format_html(
        mut self,
        renderer: impl Fn(&Value, &mut RenderSink<'_>) + Send + Sync + 'static,
    ) -> Self {
        self.renderer = Some(CellRenderer::Html(Arc::new(renderer)));
        self
    }

    /// 按整行记录与当前 `Locale` 向 `RenderSink` 渲染富文本（适合跨列拼接链接、状态徽章或操作入口）。
    pub fn render_row_html(
        mut self,
        renderer: impl Fn(&Value, &Locale, &mut RenderSink<'_>) + Send + Sync + 'static,
    ) -> Self {
        self.renderer = Some(CellRenderer::RowHtml(Arc::new(renderer)));
        self
    }

    /// 单元格末尾挂复制键，复制的是记录原文；空值不出复制键。
    pub fn copyable(mut self) -> Self {
        self.copyable = true;
        self
    }

    /// `title` 是主列那一格的整行链接与行号。复制键写在链接外，交互元素不能嵌套。
    pub(super) fn render_cell(
        &self,
        row: &Value,
        ctx: &ClosureCtx<'_>,
        title: Option<(&RecordLink, usize)>,
        sink: &mut RenderSink<'_>,
    ) {
        let value = |s: &mut RenderSink<'_>| self.render_value(row, ctx.locale(), s);
        match title {
            Some((link, number)) => write_row_title(link, number, ctx, value, sink),
            None => value(sink),
        }
        let text = match row.get(&self.key) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        if self.copyable && !text.is_empty() {
            let label = ctx.sdui("sdui-copy");
            CopyButton::make(text)
                .aria_label(CopyButton::named(ctx, &label, &self.label))
                .size(Size::Sm)
                .render_with_context(ctx, sink);
        }
    }

    fn render_value(&self, row: &Value, locale: &Locale, sink: &mut RenderSink<'_>) {
        let cell = row.get(&self.key).unwrap_or(&Value::Null);
        match &self.renderer {
            Some(CellRenderer::Text(formatter)) => {
                sink.buf.push_escaped(&formatter(cell));
                return;
            }
            Some(CellRenderer::Html(renderer)) => {
                renderer(cell, sink);
                return;
            }
            Some(CellRenderer::RowHtml(renderer)) => {
                renderer(row, locale, sink);
                return;
            }
            None => {}
        }
        match cell {
            Value::Bool(flag) => render_bool_badge(*flag, locale, sink),
            Value::Null => render_empty_cell(sink),
            Value::String(s) => sink.buf.push_escaped(s),
            other => sink.buf.push_escaped(&other.to_string()),
        }
    }
}

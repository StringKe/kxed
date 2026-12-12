use crate::i18n::Locale;
use crate::sdui::table::column::{render_bool_badge, render_empty_cell};
use crate::sdui::RenderSink;
use serde_json::Value;
use std::sync::Arc;

/// 表格卡片列的文本对齐方式。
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
    renderer: Option<CellRenderer>,
}

impl TableWidgetColumn {
    pub fn make(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            align: TableWidgetAlign::Left,
            renderer: None,
        }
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

    pub(super) fn render_cell(&self, row: &Value, locale: &Locale, sink: &mut RenderSink<'_>) {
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

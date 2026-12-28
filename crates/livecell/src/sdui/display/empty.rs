//! EmptyValue：「没有值」的淡色占位符，表格单元格与自定义页面共用同一份标记与样式。

use super::display_style;
use crate::sdui::{RenderSink, push_style};

/// 全库唯一的默认空值占位：U+2014 破折号，与负号「-」区分开；渲染处经 `empty_text()` 取当前面板的设置。
pub(crate) const EMPTY_TEXT: &str = "\u{2014}";

/// 此刻生效的空值占位：面板用 `PanelDefaults::empty_text` 改过就用它，否则是 `EMPTY_TEXT`。
pub(crate) fn empty_text() -> &'static str {
    #[cfg(feature = "fly")]
    {
        crate::fly::panel::PanelDefaults::scoped_empty_text()
    }
    #[cfg(not(feature = "fly"))]
    {
        EMPTY_TEXT
    }
}

/// 写出淡色占位 span 并登记样式；`text` 是占位文字。
pub(crate) fn render_empty(text: &str, sink: &mut RenderSink<'_>) {
    push_style(sink, display_style());
    sink.render(crate::view! {
        <span class="kxed-cell-empty">{text}</span>
    });
}

/// 淡色的空值占位（默认 U+2014 破折号，面板可改），用于表示这里没有值。
#[derive(Clone, Copy, Debug, Default)]
pub struct EmptyValue;

impl EmptyValue {
    pub fn make() -> Self {
        Self
    }

    pub(super) fn render_with_context(
        &self,
        _ctx: &crate::sdui::ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        render_empty(empty_text(), sink);
    }
}

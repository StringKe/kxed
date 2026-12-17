//! EmptyValue：「没有值」的淡色占位符，表格单元格与自定义页面共用同一份标记与样式。

use super::display_style;
use crate::sdui::{push_style, RenderSink};

/// 全库唯一的默认空值占位：破折号「—」，与负号「-」区分开；各处默认值与测试都引用它。
pub(crate) const EMPTY_TEXT: &str = "\u{2014}";

/// 写出淡色占位 span 并登记样式；`text` 是占位文字。
pub(crate) fn render_empty(text: &str, sink: &mut RenderSink<'_>) {
    push_style(sink, display_style());
    sink.render(crate::view! {
        <span class="kxed-cell-empty">{text}</span>
    });
}

/// 淡色的「-」，用于表示这里没有值。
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
        render_empty(EMPTY_TEXT, sink);
    }
}

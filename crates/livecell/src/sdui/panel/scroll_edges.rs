//! 横向可滚动条两端的箭头。是否有被裁掉的内容由 runtime 的 `scrollEdges` 写在宿主的 `data-kxed-edge-start` 与 `data-kxed-edge-end` 上，样式据此显示渐隐边缘与箭头；箭头只服务鼠标，键盘与读屏走条目本身，因此对读屏隐藏。

use crate::sdui::schema::ElementKind;
use crate::sdui::{push_style, RenderSink};

pub(crate) fn push_arrow(sink: &mut RenderSink<'_>, side: &'static str) {
    sink.buf.push_static("<button class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::PANEL_SCROLL_ARROW.default_classes());
    sink.buf.push_static("\" type=\"button\" data-kxed-scroll=\"");
    sink.buf.push_static(side);
    sink.buf
        .push_static("\" aria-hidden=\"true\" tabindex=\"-1\"></button>");
}

pub(crate) fn push_scroll_edges_style(sink: &mut RenderSink<'_>) {
    push_style(
        sink,
        crate::sdui::style!(file: "assets/panel-scroll-edges.css"),
    );
}

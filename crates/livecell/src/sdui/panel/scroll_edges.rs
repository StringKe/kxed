//! 横向可滚动条两端的箭头。是否有被裁掉的内容由 runtime 的 `scrollEdges` 写在宿主的 `data-kxed-edge-start` 与 `data-kxed-edge-end` 上，样式据此显示渐隐边缘与箭头；箭头只服务鼠标，键盘与读屏走条目本身，因此对读屏隐藏。

use crate::sdui::schema::ElementKind;
use crate::sdui::{push_style, view, RenderSink, RenderSsr};

pub(crate) fn push_arrow(sink: &mut RenderSink<'_>, side: &'static str) {
    let class = ElementKind::PANEL_SCROLL_ARROW.default_classes();
    view! {
        <button class={class} type="button" data-kxed-scroll={side} aria-hidden="true" tabindex="-1"></button>
    }
    .render_to(sink);
}

pub(crate) fn push_scroll_edges_style(sink: &mut RenderSink<'_>) {
    push_style(
        sink,
        crate::sdui::style!(file: "assets/panel-scroll-edges.css"),
    );
}

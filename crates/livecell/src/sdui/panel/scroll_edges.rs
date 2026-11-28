//! 横向可滚动条两端的箭头。是否有被裁掉的内容由 runtime 的 `scrollEdges` 写在宿主的 `data-kxed-edge-start` 与 `data-kxed-edge-end` 上，样式据此显示渐隐边缘与箭头；箭头只服务鼠标，键盘与读屏走条目本身，因此对读屏隐藏。

use crate::sdui::schema::ElementKind;
use crate::sdui::{Html, HtmlButton, ToHtml};

pub(crate) fn arrows() -> [Html; 2] {
    ["start", "end"].map(|side| {
        HtmlButton::new()
            .class(ElementKind::PANEL_SCROLL_ARROW.default_classes())
            .r#type("button")
            .data("kxed-scroll", side)
            .aria("hidden", "true")
            .attr("tabindex", "-1")
            .to_html()
    })
}

pub(crate) fn style(html: Html) -> Html {
    html.style(crate::sdui::style!(file: "assets/panel-scroll-edges.css"))
}

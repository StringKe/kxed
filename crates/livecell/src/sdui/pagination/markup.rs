//! Pagination、表格分页条与列表翻页共用的 DOM：外层 `<nav>`、页码项、方向图标、省略号、简洁页码与每页条数下拉。三处只在「去哪一页」的来源上不同，class 与结构只有这一份。

use super::{PAGINATION, PAGINATION_ITEM};
use crate::sdui::fields::select_panel::simple::SimpleSelect;
use crate::sdui::schema::Size;
use crate::sdui::{AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr, Style};

#[derive(Clone, Copy)]
pub(crate) enum Step {
    First,
    Previous,
    Next,
    Last,
}

impl Step {
    pub(crate) const fn relation(self) -> Option<&'static str> {
        match self {
            Self::Previous => Some("prev"),
            Self::Next => Some("next"),
            Self::First | Self::Last => None,
        }
    }

    pub(crate) const fn content(self) -> PreEscaped<&'static str> {
        PreEscaped(match self {
            Self::First => {
                "<span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"first\"></span>"
            }
            Self::Previous => {
                "<span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"prev\"></span>"
            }
            Self::Next => {
                "<span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"next\"></span>"
            }
            Self::Last => {
                "<span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"last\"></span>"
            }
        })
    }
}

pub(crate) fn pagination_style() -> Style {
    crate::sdui::style!(file: "assets/pagination.css")
}

/// 页码、下拉与跳页输入读同一个 `data-kxed-size`。
pub(crate) fn nav_attrs(size: Size, label: &str) -> AttrBag {
    let attrs = AttrBag::new()
        .class(PAGINATION.default_classes())
        .aria("label", label);
    match size.data_value() {
        Some(size) => attrs.data(Size::DATA, size),
        None => attrs,
    }
}

pub(crate) fn render_list(sink: &mut RenderSink<'_>, body: impl FnOnce(&mut RenderSink<'_>)) {
    sink.buf.push_static("<ul class=\"kxed-pagination-list\">");
    body(sink);
    sink.buf.push_static("</ul>");
}

pub(crate) fn render_item(sink: &mut RenderSink<'_>, body: impl FnOnce(&mut RenderSink<'_>)) {
    sink.buf.push_static("<li>");
    body(sink);
    sink.buf.push_static("</li>");
}

/// 可去的页渲染成导航链接，浏览器回退、新标签打开与复制地址都落回同一页。
pub(crate) fn render_link(
    href: &str,
    label: &str,
    content: impl RenderSsr,
    relation: Option<&str>,
    current: bool,
    sink: &mut RenderSink<'_>,
) {
    sink.buf.push_static("<a class=\"");
    sink.buf
        .push_attr_escaped(PAGINATION_ITEM.default_classes());
    sink.buf.push_static("\"");
    if current {
        sink.buf.push_static(" aria-current=\"page\"");
    }
    sink.buf.push_static(" aria-label=\"");
    sink.buf.push_attr_escaped(label);
    sink.buf.push_static("\" data-livecell-navigate=\"\" href=\"");
    sink.buf.push_attr_escaped(href);
    sink.buf.push_static("\"");
    if let Some(relation) = relation {
        sink.buf.push_static(" rel=\"");
        sink.buf.push_attr_escaped(relation);
        sink.buf.push_static("\"");
    }
    sink.buf.push_static(">");
    content.render_to(sink);
    sink.buf.push_static("</a>");
}

/// 页码按钮的骨架。无处可去的控件由调用方加 `disabled`：没有 href 的 `<a>` 不可聚焦，键盘用户会直接跳过它而不知道原因。
#[allow(dead_code)]
pub(crate) fn button_attrs(label: &str) -> AttrBag {
    AttrBag::new()
        .class(PAGINATION_ITEM.default_classes())
        .aria("label", label)
        .attr("type", "button")
}

pub(crate) fn render_disabled(label: &str, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<button class=\"");
    sink.buf
        .push_attr_escaped(PAGINATION_ITEM.default_classes());
    sink.buf.push_static("\" aria-label=\"");
    sink.buf.push_attr_escaped(label);
    sink.buf.push_static("\" disabled type=\"button\">");
    content.render_to(sink);
    sink.buf.push_static("</button>");
}

pub(crate) fn render_gap(sink: &mut RenderSink<'_>) {
    sink.buf.push_static(
        "<li><span class=\"kxed-pagination-ellipsis\" aria-hidden=\"true\">...</span></li>",
    );
}

/// 总页数未知或只要一个位置提示时的「当前页 / 总页数」。
pub(crate) fn render_simple_pager(text: &str, sink: &mut RenderSink<'_>) {
    sink.buf
        .push_static("<li><span class=\"kxed-pagination-simple-pager\" aria-current=\"page\">");
    sink.buf.push_escaped(text);
    sink.buf.push_static("</span></li>");
}

/// 每页条数下拉。可见文字写在选项里（「20 / page」），控件名由 `aria-label` 给出。
pub(crate) fn render_size_select(select: SimpleSelect, size: Size, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<div class=\"kxed-pagination-size\">");
    select
        .compact()
        .size(size)
        .trigger_class("kxed-pagination-select")
        .render(sink);
    sink.buf.push_static("</div>");
}

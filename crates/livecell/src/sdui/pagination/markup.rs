//! Pagination、表格分页条与列表翻页共用的 DOM：外层 `<nav>`、页码项、方向图标、省略号、简洁页码与每页条数下拉。三处只在「去哪一页」的来源上不同，class 与结构只有这一份。

use super::{PAGINATION, PAGINATION_ITEM};
use crate::sdui::fields::select_panel::simple::SimpleSelect;
use crate::sdui::schema::Size;
use crate::sdui::{
    view, AttrBag, AttrBagExt, HtmlBuffer, PreEscaped, RenderSink, RenderSsr, Style,
};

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
    let mut inner_buf = HtmlBuffer::new();
    {
        let mut inner_sink = RenderSink::new(&mut inner_buf, sink.assets);
        body(&mut inner_sink);
    }
    let inner = inner_buf.into_string();
    view! {
        <ul class="kxed-pagination-list">{PreEscaped(&inner)}</ul>
    }
    .render_to(sink);
}

pub(crate) fn render_item(sink: &mut RenderSink<'_>, body: impl FnOnce(&mut RenderSink<'_>)) {
    let mut inner_buf = HtmlBuffer::new();
    {
        let mut inner_sink = RenderSink::new(&mut inner_buf, sink.assets);
        body(&mut inner_sink);
    }
    let inner = inner_buf.into_string();
    view! {
        <li>{PreEscaped(&inner)}</li>
    }
    .render_to(sink);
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
    let item_class = PAGINATION_ITEM.default_classes();
    let aria_current = current.then_some("page");
    view! {
        <a
            class={item_class}
            aria-current={aria_current}
            aria-label={label}
            data-livecell-navigate=""
            href={href}
            rel={relation}
        >
            {&content}
        </a>
    }
    .render_to(sink);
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
    let item_class = PAGINATION_ITEM.default_classes();
    view! {
        <button class={item_class} aria-label={label} disabled type="button">
            {&content}
        </button>
    }
    .render_to(sink);
}

pub(crate) fn render_gap(sink: &mut RenderSink<'_>) {
    view! {
        <li><span class="kxed-pagination-ellipsis" aria-hidden="true">"..."</span></li>
    }
    .render_to(sink);
}

/// 总页数未知或只要一个位置提示时的「当前页 / 总页数」。
pub(crate) fn render_simple_pager(text: &str, sink: &mut RenderSink<'_>) {
    view! {
        <li><span class="kxed-pagination-simple-pager" aria-current="page">{text}</span></li>
    }
    .render_to(sink);
}

/// 每页条数下拉。可见文字写在选项里（「20 / page」），控件名由 `aria-label` 给出。
pub(crate) fn render_size_select(select: SimpleSelect, size: Size, sink: &mut RenderSink<'_>) {
    let mut inner_buf = HtmlBuffer::new();
    {
        let mut inner_sink = RenderSink::new(&mut inner_buf, sink.assets);
        select
            .compact()
            .size(size)
            .trigger_class("kxed-pagination-select")
            .render(&mut inner_sink);
    }
    let inner = inner_buf.into_string();
    view! {
        <div class="kxed-pagination-size">{PreEscaped(&inner)}</div>
    }
    .render_to(sink);
}

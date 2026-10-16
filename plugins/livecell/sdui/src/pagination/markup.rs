//! Pagination、表格分页条与列表翻页共用的 DOM：外层 `<nav>`、页码项、方向图标、省略号、
//! 简洁页码与每页条数下拉。三处只在「去哪一页」的来源上不同，class 与结构只有这一份。

use super::{PAGINATION, PAGINATION_ITEM};
use crate::schema::{ElementKind, Size};
use crate::{
    Html, HtmlA, HtmlButton, HtmlLabel, HtmlLi, HtmlNav, HtmlSelect, HtmlSpan, HtmlUl, Style,
    ToHtml,
};

#[derive(Clone, Copy)]
pub(crate) enum Step {
    First,
    Previous,
    Next,
    Last,
}

impl Step {
    const fn icon(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Previous => "prev",
            Self::Next => "next",
            Self::Last => "last",
        }
    }

    pub(crate) const fn relation(self) -> Option<&'static str> {
        match self {
            Self::Previous => Some("prev"),
            Self::Next => Some("next"),
            Self::First | Self::Last => None,
        }
    }

    pub(crate) fn content(self) -> Html {
        HtmlSpan::new()
            .class("kxed-pagination-icon")
            .data("icon", self.icon())
            .aria("hidden", "true")
            .to_html()
    }
}

pub(crate) fn pagination_style() -> Style {
    crate::style!(file: "assets/pagination.css")
}

/// `md` 是缺省档，不写属性；其余档位写 `data-kxed-size`，页码、下拉与跳页输入读同一个值。
pub(crate) const fn size_attr(size: Size) -> Option<&'static str> {
    match size {
        Size::Xs => Some("xs"),
        Size::Sm => Some("sm"),
        Size::Md => None,
        Size::Lg => Some("lg"),
    }
}

pub(crate) fn nav(size: Size, label: &str) -> HtmlNav {
    let nav = HtmlNav::new()
        .class(PAGINATION.default_classes())
        .aria("label", label);
    match size_attr(size) {
        Some(size) => nav.data("kxed-size", size),
        None => nav,
    }
}

pub(crate) fn list(items: Vec<Html>) -> Html {
    HtmlUl::new()
        .class("kxed-pagination-list")
        .children(items)
        .to_html()
}

pub(crate) fn item(control: Html) -> Html {
    HtmlLi::new().child(control).to_html()
}

/// 可去的页渲染成导航链接，浏览器回退、新标签打开与复制地址都落回同一页。
pub(crate) fn link(
    href: String,
    label: &str,
    content: Html,
    relation: Option<&str>,
    current: bool,
) -> Html {
    let mut anchor = HtmlA::new()
        .class(PAGINATION_ITEM.default_classes())
        .href(href)
        .aria("label", label)
        .data("livecell-navigate", "")
        .child(content);
    if let Some(relation) = relation {
        anchor = anchor.rel(relation);
    }
    if current {
        anchor = anchor.aria("current", "page");
    }
    anchor.to_html()
}

/// 页码按钮的骨架。无处可去的控件由调用方加 `disabled`：没有 href 的 `<a>` 不可聚焦，
/// 键盘用户会直接跳过它而不知道原因。
pub(crate) fn button(label: &str, content: Html) -> HtmlButton {
    HtmlButton::new()
        .class(PAGINATION_ITEM.default_classes())
        .r#type("button")
        .aria("label", label)
        .child(content)
}

pub(crate) fn disabled(label: &str, content: Html) -> Html {
    button(label, content).disabled().to_html()
}

pub(crate) fn gap() -> Html {
    item(
        HtmlSpan::new()
            .class("kxed-pagination-ellipsis")
            .aria("hidden", "true")
            .child(Html::text("..."))
            .to_html(),
    )
}

/// 总页数未知或只要一个位置提示时的「当前页 / 总页数」。
pub(crate) fn simple_pager(text: &str) -> Html {
    item(
        HtmlSpan::new()
            .class("kxed-pagination-simple-pager")
            .aria("current", "page")
            .child(Html::text(text))
            .to_html(),
    )
}

/// 每页条数下拉。可见文字写在选项里（「20 / page」），控件名由 `aria-label` 给出。
pub(crate) fn size_select(select: HtmlSelect, size: Size) -> Html {
    let mut select = select
        .class(ElementKind::INPUT.default_classes())
        .class(ElementKind::SELECT.default_classes())
        .class("kxed-pagination-select");
    if let Some(size) = size_attr(size) {
        select = select.data("kxed-size", size);
    }
    HtmlLabel::new()
        .class("kxed-pagination-size")
        .child(select)
        .to_html()
}

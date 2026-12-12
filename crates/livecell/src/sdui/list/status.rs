//! 列表的四种非数据状态与翻页控件。加载中是 `role="status"` 的骨架，空状态是普通说明，取数失败是 `role="alert"` 并在可重试时给出重试链接，无权限只给出说明、不重试也不显示任何记录。

use super::state::{ListPaging, ListState};
use super::List;
use crate::sdui::pagination::markup::{self, Step};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size};
use crate::sdui::table::LoadStatus;
use crate::sdui::{push_style, AttrBagExt, Color, RenderSink};

/// 一次渲染展示的状态。临时失败保留了上一次的记录时，错误与记录同时展示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListView {
    Forbidden,
    Loading,
    Error { records: bool },
    Empty,
    Ready,
}

impl ListView {
    pub fn of(state: &ListState) -> Self {
        if state.forbidden().is_some() {
            return Self::Forbidden;
        }
        let has_records = !state.records().is_empty();
        match state.status() {
            LoadStatus::Failed(_) => Self::Error {
                records: has_records,
            },
            LoadStatus::Idle | LoadStatus::Loading if !has_records => Self::Loading,
            _ if has_records => Self::Ready,
            _ => Self::Empty,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden",
            Self::Loading => "loading",
            Self::Error { .. } => "error",
            Self::Empty => "empty",
            Self::Ready => "ready",
        }
    }

    pub const fn shows_records(self) -> bool {
        matches!(self, Self::Ready | Self::Error { records: true })
    }
}

pub(super) fn render_banner(
    list: &List,
    ctx: &ClosureCtx<'_>,
    view: ListView,
    sink: &mut RenderSink<'_>,
) {
    let texts = &list.texts;
    let state = &list.state;
    match view {
        ListView::Ready => {}
        ListView::Forbidden => {
            let message = state
                .forbidden()
                .filter(|message| !message.is_empty())
                .map_or_else(|| texts.forbidden.get(ctx), str::to_string);
            sink.buf
                .push_static("<div class=\"kxed-list-state kxed-list-forbidden\">");
            render_title(&message, sink);
            sink.buf.push_static("</div>");
        }
        ListView::Loading => {
            sink.buf.push_static(
                "<div class=\"kxed-list-state kxed-list-loading\" role=\"status\" aria-busy=\"true\"><span class=\"kxed-sr-only\">",
            );
            sink.buf.push_escaped(&texts.loading.get(ctx));
            sink.buf.push_static(
                "</span><div class=\"kxed-list-skeleton\" aria-hidden=\"true\"><div class=\"kxed-list-skeleton-row\"></div><div class=\"kxed-list-skeleton-row\"></div><div class=\"kxed-list-skeleton-row\"></div></div></div>",
            );
        }
        ListView::Error { .. } => {
            let Some(error) = state.status().error() else {
                return;
            };
            sink.buf
                .push_static("<div class=\"kxed-list-state kxed-list-error\" role=\"alert\">");
            render_title(&texts.error.get(ctx), sink);
            sink.buf.push_static("<p>");
            sink.buf.push_escaped(&error.localized_message(ctx));
            sink.buf.push_static("</p>");
            if error.is_retryable() {
                sink.buf.push_static("<a class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::LINK.default_classes());
                sink.buf.push_static("\" href=\"");
                sink.buf.push_attr_escaped(&state.current_url());
                sink.buf.push_static("\" data-livecell-navigate=\"\">");
                sink.buf.push_escaped(&texts.retry.get(ctx));
                sink.buf.push_static("</a>");
            }
            sink.buf.push_static("</div>");
        }
        ListView::Empty => {
            sink.buf
                .push_static("<div class=\"kxed-list-state kxed-list-empty\">");
            render_title(&texts.empty.get(ctx), sink);
            if let Some(description) = &texts.empty_description {
                sink.buf.push_static("<p>");
                sink.buf.push_escaped(&description.get(ctx));
                sink.buf.push_static("</p>");
            }
            if let Some(actions) = &list.empty_actions {
                sink.buf.push_static("<div class=\"kxed-list-actions\">");
                actions.get(ctx).render(ctx, sink);
                sink.buf.push_static("</div>");
            }
            sink.buf.push_static("</div>");
        }
    }
}

fn render_title(text: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p class=\"kxed-list-state-title\">");
    sink.buf.push_escaped(text);
    sink.buf.push_static("</p>");
}

/// 页码模式给上一页、当前页与下一页；「加载更多」模式只给一个追加链接。都没有可去之处时不渲染。
pub(super) fn render_pagination(list: &List, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let state = &list.state;
    let texts = &list.texts;
    if state.paging() == ListPaging::LoadMore && !state.query().uses_cursor() {
        let Some(url) = state.more_url() else {
            return;
        };
        sink.buf
            .push_static("<div class=\"kxed-list-more\"><a class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::BUTTON.default_classes());
        sink.buf.push_static(" ");
        sink.buf.push_attr_escaped(Color::Default.class());
        sink.buf.push_static("\" href=\"");
        sink.buf.push_attr_escaped(&url);
        sink.buf.push_static("\" data-livecell-navigate=\"\">");
        sink.buf.push_escaped(&texts.more.get(ctx));
        sink.buf.push_static("</a></div>");
        return;
    }
    let previous = state.previous_url();
    let next = state.next_url();
    if previous.is_none() && next.is_none() {
        return;
    }
    let nav = markup::nav_attrs(Size::Sm, &texts.pagination.get(ctx))
        .class("kxed-pagination-simple")
        .class("kxed-list-pagination");
    sink.buf.push_static("<nav");
    nav.write_to(sink.buf);
    sink.buf.push_static(">");
    markup::render_list(sink, |sink| {
        render_step(&texts.previous.get(ctx), previous.as_deref(), Step::Previous, sink);
        if !state.query().uses_cursor() {
            let current = match state.total_pages() {
                Some(total) => format!("{} / {total}", state.query().page()),
                None => state.query().page().to_string(),
            };
            markup::render_simple_pager(&current, sink);
        }
        render_step(&texts.next.get(ctx), next.as_deref(), Step::Next, sink);
    });
    sink.buf.push_static("</nav>");
    push_style(sink, markup::pagination_style());
}

fn render_step(label: &str, url: Option<&str>, kind: Step, sink: &mut RenderSink<'_>) {
    markup::render_item(sink, |sink| match url {
        Some(url) => markup::render_link(url, label, kind.content(), kind.relation(), false, sink),
        None => markup::render_disabled(label, kind.content(), sink),
    });
}

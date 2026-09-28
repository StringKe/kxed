//! 列表的四种非数据状态与翻页控件。加载中是 `role="status"` 的骨架，空状态是普通说明，
//! 取数失败是 `role="alert"` 并在可重试时给出重试链接，无权限只给出说明、不重试也不显示任何记录。

use super::state::{ListPaging, ListState};
use super::List;
use crate::schema::{ClosureCtx, ElementKind, Size, Variant};
use crate::table::LoadStatus;
use crate::{Color, Html, HtmlA, HtmlButton, HtmlDiv, HtmlNav, HtmlP, HtmlSpan, ToHtml};

/// 一次渲染展示的状态。临时失败保留了上一次的记录时，错误与记录同时展示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListView {
    Denied,
    Loading,
    Error { records: bool },
    Empty,
    Ready,
}

impl ListView {
    pub fn of(state: &ListState) -> Self {
        if state.denied().is_some() {
            return Self::Denied;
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
            Self::Denied => "denied",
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

pub(super) fn banner(list: &List, ctx: &ClosureCtx<'_>, view: ListView) -> Option<Html> {
    let texts = &list.texts;
    let state = &list.state;
    let html = match view {
        ListView::Ready => return None,
        ListView::Denied => {
            let message = state
                .denied()
                .filter(|message| !message.is_empty())
                .map_or_else(|| texts.denied.get(ctx), str::to_string);
            panel("kxed-list-denied", None)
                .child(title(&message))
                .to_html()
        }
        ListView::Loading => {
            let skeleton = HtmlDiv::new()
                .class("kxed-list-skeleton")
                .aria("hidden", "true")
                .children((0..3).map(|_| HtmlDiv::new().class("kxed-list-skeleton-row").to_html()));
            panel("kxed-list-loading", Some("status"))
                .aria("busy", "true")
                .child(
                    HtmlSpan::new()
                        .class("kxed-sr-only")
                        .child(Html::text(&texts.loading.get(ctx))),
                )
                .child(skeleton)
                .to_html()
        }
        ListView::Error { .. } => {
            let error = state.status().error()?;
            let mut alert = panel("kxed-list-error", Some("alert"))
                .child(title(&texts.error.get(ctx)))
                .child(HtmlP::new().child(Html::text(error.message())));
            if error.is_retryable() {
                alert = alert.child(
                    HtmlA::new()
                        .class(ElementKind::LINK.default_classes())
                        .href(state.current_url())
                        .data("livecell-navigate", "")
                        .child(Html::text(&texts.retry.get(ctx))),
                );
            }
            alert.to_html()
        }
        ListView::Empty => {
            let mut empty = panel("kxed-list-empty", None).child(title(&texts.empty.get(ctx)));
            if let Some(description) = &texts.empty_description {
                empty = empty.child(HtmlP::new().child(Html::text(&description.get(ctx))));
            }
            if let Some(actions) = &list.empty_actions {
                empty = empty.child(
                    HtmlDiv::new()
                        .class("kxed-list-actions")
                        .child(actions.get(ctx).render(ctx)),
                );
            }
            empty.to_html()
        }
    };
    Some(html)
}

fn panel(kind: &str, role: Option<&str>) -> HtmlDiv {
    let panel = HtmlDiv::new().class("kxed-list-state").class(kind);
    match role {
        Some(role) => panel.role(role),
        None => panel,
    }
}

fn title(text: &str) -> HtmlP {
    HtmlP::new()
        .class("kxed-list-state-title")
        .child(Html::text(text))
}

/// 页码模式给上一页、当前页与下一页；「加载更多」模式只给一个追加链接。都没有可去之处时不渲染。
pub(super) fn pagination(list: &List, ctx: &ClosureCtx<'_>) -> Option<Html> {
    let state = &list.state;
    let texts = &list.texts;
    if state.paging() == ListPaging::LoadMore && !state.query().uses_cursor() {
        let url = state.more_url()?;
        let mut link = HtmlA::new()
            .class(ElementKind::BUTTON.default_classes())
            .class(Color::Gray.class())
            .class(Size::Medium.class())
            .href(url)
            .data("livecell-navigate", "")
            .child(Html::text(&texts.more.get(ctx)));
        if let Some(variant) = Variant::Outlined.class() {
            link = link.class(variant);
        }
        return Some(HtmlDiv::new().class("kxed-list-more").child(link).to_html());
    }
    let previous = state.previous_url();
    let next = state.next_url();
    if previous.is_none() && next.is_none() {
        return None;
    }
    let current = match state.total_pages() {
        Some(total) => format!("{} / {total}", state.query().page()),
        None => state.query().page().to_string(),
    };
    let current = HtmlSpan::new()
        .aria("current", "page")
        .child(Html::text(&current));
    Some(
        HtmlNav::new()
            .class("kxed-list-pagination")
            .aria("label", texts.pagination.get(ctx))
            .child(step(&texts.previous.get(ctx), previous, "prev"))
            .child(if state.query().uses_cursor() {
                Html::default()
            } else {
                current.to_html()
            })
            .child(step(&texts.next.get(ctx), next, "next"))
            .to_html(),
    )
}

/// 不可用的方向渲染成 disabled 按钮：没有 href 的 `<a>` 不可聚焦，键盘用户会跳过它而不知道原因。
fn step(label: &str, url: Option<String>, relation: &str) -> Html {
    match url {
        Some(url) => HtmlA::new()
            .class("kxed-list-page-link")
            .href(url)
            .rel(relation)
            .data("livecell-navigate", "")
            .child(Html::text(label))
            .to_html(),
        None => HtmlButton::new()
            .class("kxed-list-page-link")
            .r#type("button")
            .disabled()
            .child(Html::text(label))
            .to_html(),
    }
}

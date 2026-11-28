//! 单块卡片的数据状态：加载、无数据、读取失败、无权与不存在各自一句话，与真实的 0 分开；更新时间与过期标记写在标题行右侧，读数的时效一眼可见。

use super::utc::minute_utc;
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{Button, Html, HtmlP, HtmlSpan, HtmlTime, Skeleton, ToHtml, ViewState};
use serde_json::Value;
use std::time::SystemTime;

/// 一块卡片此刻的数据状态、取数时间与过期标记。外壳的 `state`、`updated_at` 与 `stale` 求值后就是它；由宿主页面裁决状态时（Fly 仪表盘页按取数结果）经 [`super::Widget::status`] 整份交出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetStatus {
    pub state: ViewState,
    pub updated_at: Option<SystemTime>,
    pub stale: bool,
    pub(super) retry: Option<(String, Vec<Value>)>,
}

impl WidgetStatus {
    pub fn new(state: ViewState) -> Self {
        Self {
            state,
            updated_at: None,
            stale: false,
            retry: None,
        }
    }

    /// 读取失败时在状态说明下放一个重试按钮，发出 `action` 与 `arguments`，只重取这一块卡片。
    pub fn with_retry(mut self, action: impl Into<String>, arguments: Vec<Value>) -> Self {
        self.retry = Some((action.into(), arguments));
        self
    }

    /// 读数的取数时刻，通常是 `SystemTime::now()`；显示写法见 `WidgetChrome::updated_at`。
    pub fn with_updated_at(mut self, time: SystemTime) -> Self {
        self.updated_at = Some(time);
        self
    }

    pub fn with_stale(mut self, stale: bool) -> Self {
        self.stale = stale;
        self
    }
}

/// 卡片上 `data-state` 的取值；就绪时不写。
pub(super) fn state_name(state: &ViewState) -> Option<&'static str> {
    match state {
        ViewState::Ready => None,
        ViewState::Loading => Some("loading"),
        ViewState::Empty => Some("empty"),
        ViewState::Error(_) => Some("error"),
        ViewState::Forbidden => Some("forbidden"),
        ViewState::NotFound => Some("not-found"),
    }
}

/// 非就绪时替代 widget body。加载中是段落骨架（`role="status"` 带读屏文案），读数到达时卡片高度变化最小；其余状态是一句话，读取失败用 `role="alert"`，带重试动作时句子后面跟一个重试按钮。
pub(super) fn body(status: &WidgetStatus, ctx: &ClosureCtx<'_>) -> Html {
    if status.state == ViewState::Loading {
        return Skeleton::make().without_title().active().render_schema(ctx);
    }
    let line = line(&status.state, ctx);
    match (&status.state, &status.retry) {
        (ViewState::Error(_), Some((action, arguments))) => {
            let retry = Button::make(ctx.sdui("sdui-retry"))
                .action(action.clone())
                .arguments(arguments.clone());
            Html::fragment([line, retry.render_with_context(ctx)])
        }
        _ => line,
    }
}

fn line(state: &ViewState, ctx: &ClosureCtx<'_>) -> Html {
    let (text, role) = match state {
        ViewState::Ready | ViewState::Loading => return Html::default(),
        ViewState::Empty => (ctx.sdui("sdui-widget-empty"), None),
        ViewState::Error(message) if !message.is_empty() => (message.clone(), Some("alert")),
        ViewState::Error(_) => (ctx.sdui("sdui-status-error"), Some("alert")),
        ViewState::Forbidden => (ctx.sdui("sdui-status-forbidden"), None),
        ViewState::NotFound => (ctx.sdui("sdui-status-not-found"), None),
    };
    let mut line = HtmlP::new().class("kxed-widget-status");
    if let Some(role) = role {
        line = line.role(role);
    }
    line.child(Html::text(&text)).to_html()
}

/// 标题行右侧的更新时间；`stale` 为真时显示数据可能已过期，两者都没有时不渲染。时刻是文案后面的 `<time>`：服务端写 UTC，runtime 按 `data-livecell-local-time` 换成查看者的时区。
pub(super) fn freshness(
    ctx: &ClosureCtx<'_>,
    updated: Option<SystemTime>,
    stale: bool,
) -> Option<Html> {
    let (key, time) = match (stale, updated) {
        (false, None) => return None,
        (false, Some(time)) => ("sdui-widget-updated", Some(time)),
        (true, Some(time)) => ("sdui-widget-stale-since", Some(time)),
        (true, None) => ("sdui-widget-stale", None),
    };
    let mut note = HtmlSpan::new()
        .class("kxed-widget-updated")
        .child(Html::text(&ctx.sdui(key)));
    if let Some(time) = time {
        let (machine, text) = minute_utc(time);
        note = note.child(Html::text(" ")).child(
            HtmlTime::new()
                .datetime(machine)
                .data("livecell-local-time", "datetime")
                .child(Html::text(&text)),
        );
    }
    Some(note.to_html())
}

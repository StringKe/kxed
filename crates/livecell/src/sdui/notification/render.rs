//! 通知列表的渲染。产出的结构接在 runtime 的 `livecell-notifications` 槽位里，关闭仍走 runtime 已有的 `$notifications.close` 目标，schema 层不引入第二条通知协议。

use super::payload::{decode, NotificationPayload};
use super::style::NOTIFICATION_STYLE;
use crate::hooks::{HookAmbient, HookPayload, OverlayHook, RenderHookRegistry, RenderHookRuntime};
use crate::sdui::schema::ElementKind;
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlP, HtmlSection, HtmlSpan, ToHtml};
use crate::{Language, NotificationRecord, NotificationRenderer, PageLanguage, RenderCtx};
use serde_json::json;
use std::sync::Arc;

/// `kxedNotification` 到点后点击带这个标记的关闭键，自动关闭与手动关闭发出的报文完全一致。
const DISMISS_MARKER: &str = "kxed-notification-dismiss";
const CLOSE_KEY: &str = "sdui-notification-close";

/// 同时显示的通知条数。
pub const DEFAULT_NOTIFICATION_LIMIT: usize = 5;

/// 通知列表的渲染配置。关闭键的可访问名默认按 `Builtin::text` 的顺序取；同时显示的条数可调，其余外观全部由 `ElementKind` 槽位与样式表决定。
#[derive(Clone, Debug)]
pub struct NotificationTheme {
    close_label: Option<String>,
    limit: usize,
    render_hooks: Option<Arc<RenderHookRegistry>>,
}

impl NotificationTheme {
    pub fn new() -> Self {
        Self {
            close_label: None,
            limit: DEFAULT_NOTIFICATION_LIMIT,
            render_hooks: None,
        }
    }

    pub fn with_render_hooks(mut self, registry: Arc<RenderHookRegistry>) -> Self {
        self.render_hooks = Some(registry);
        self
    }

    /// 应用自定的关闭键文案，设定后所有 locale 都用这一种。
    pub fn close_label(mut self, label: impl Into<String>) -> Self {
        self.close_label = Some(label.into());
        self
    }

    /// 同时显示的最多条数，至少 1。超出的通知按投递顺序排队，前面的关闭或到点消失后依次显示，计时从显示时开始。
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    /// 脱离 runtime 按英文渲染，等同 `render_localized(notifications, &Language::default())`。
    pub fn render(&self, notifications: &[NotificationRecord]) -> Html {
        self.render_localized(notifications, &Language::default())
    }

    /// 两个 live region 始终渲染，哪怕当前没有通知：读屏只播报已存在区域内部的变化，区域跟内容一起插入等于不播报。空区域没有子元素，因此也不占高度。
    pub fn render_localized(
        &self,
        notifications: &[NotificationRecord],
        page: &impl PageLanguage,
    ) -> Html {
        if let Some(registry) = &self.render_hooks {
            if has_notification_hooks(registry) {
                let hook_ctx = RenderCtx::new("notifications", 0)
                    .with_locale(page.locale(), page.catalog())
                    .with_hook_runtime(RenderHookRuntime::new(registry, HookAmbient::new()));
                return self.render_inner(notifications, page, Some(&hook_ctx));
            }
        }
        self.render_inner(notifications, page, None)
    }

    pub fn render_with_ctx(
        &self,
        notifications: &[NotificationRecord],
        ctx: &RenderCtx<'_>,
    ) -> Html {
        if ctx.hook_runtime().is_some() {
            return self.render_inner(notifications, ctx, Some(ctx));
        }
        if let Some(registry) = &self.render_hooks {
            if has_notification_hooks(registry) {
                let attached =
                    ctx.with_hook_runtime(RenderHookRuntime::new(registry, HookAmbient::new()));
                return self.render_inner(notifications, ctx, Some(&attached));
            }
        }
        self.render_inner(notifications, ctx, None)
    }

    fn render_inner(
        &self,
        notifications: &[NotificationRecord],
        page: &impl PageLanguage,
        hook_ctx: Option<&RenderCtx<'_>>,
    ) -> Html {
        let close_label = match &self.close_label {
            Some(label) => label.clone(),
            None => crate::sdui::i18n::builtin().text(page, CLOSE_KEY),
        };
        let list_before = hook_ctx.and_then(|rc| {
            rc.render_hook_html(
                OverlayHook::NotificationListBefore,
                HookPayload::Notification {
                    id: None,
                    level: "",
                },
            )
        });
        let mut alert = region("alert", "assertive");
        let mut status = region("status", "polite");
        for record in notifications.iter().take(self.limit) {
            let payload = decode(&record.message);
            let item_after = hook_ctx.and_then(|rc| {
                rc.render_hook_html(
                    OverlayHook::NotificationItemAfter,
                    HookPayload::Notification {
                        id: Some(&record.id),
                        level: &record.level,
                    },
                )
            });
            let item = item(record, &payload, &close_label, item_after);
            if payload.assertive {
                alert = alert.child(item);
            } else {
                status = status.child(item);
            }
        }
        let list = HtmlDiv::new()
            .class(ElementKind::NOTIFICATION_LIST.default_classes())
            .data("livecell-key", "notifications")
            .child(alert.to_html())
            .child(status.to_html())
            .to_html();
        let html = match list_before {
            Some(before) => Html::fragment([before, list]),
            None => list,
        };
        html.style(NOTIFICATION_STYLE)
            // 动作按钮以封存的 HTML 字符串进载荷，带不上自己的资产；它们的 Tooltip 样式由通知列表带上。
            .style(crate::sdui::overlay::overlay_style())
    }

    /// 关闭键文案按通知所在 page 的 locale 与应用目录取。
    pub fn renderer(self) -> NotificationRenderer {
        NotificationRenderer::new_localized(move |notifications, language| {
            self.render_localized(notifications, language)
        })
    }
}

/// 两个子元素的顺序就是 `.kxed-notification` 两列网格的顺序：正文占第一列，关闭键占第二列。
fn item(
    record: &NotificationRecord,
    payload: &NotificationPayload,
    close_label: &str,
    item_after: Option<Html>,
) -> Html {
    let id = safe_id(&record.id);
    let mut item = HtmlDiv::new()
        .class(ElementKind::NOTIFICATION.default_classes())
        .data("livecell-key", format!("notification:{id}"))
        .data("notification-id", &record.id)
        .data("level", &record.level)
        .data("read", record.read.to_string());
    if let Some(color) = &payload.color {
        item = item.class(color);
    }
    for class in &payload.classes {
        item = item.class(class);
    }
    item = timer(item, &id, payload);
    item = item.child(content(payload));
    if let Some(after) = item_after {
        item = item.child(after);
    }
    if !id.is_empty() {
        item = item.child(close_button(&id, close_label));
    }
    item.to_html()
}

fn has_notification_hooks(registry: &RenderHookRegistry) -> bool {
    registry.has_slot(&OverlayHook::NotificationListBefore.into())
        || registry.has_slot(&OverlayHook::NotificationItemAfter.into())
}

fn close_button(id: &str, label: &str) -> Html {
    HtmlButton::new()
        .r#type("button")
        .class(ElementKind::NOTIFICATION_CLOSE.default_classes())
        .data(DISMISS_MARKER, "")
        .aria("label", label)
        .data("livecell-click", "$notifications.close")
        .data("livecell-params", json!([{ "id": id }]).to_string())
        .child(
            HtmlSpan::new()
                .aria("hidden", "true")
                .child(crate::sdui::close_icon())
                .to_html(),
        )
        .to_html()
}

impl Default for NotificationTheme {
    fn default() -> Self {
        Self::new()
    }
}

/// 默认渲染器。开了 `sdui` 的 `LivecellPlugin` 构造时已装上它；直接用 runtime 时经 `LivecellRuntime::set_notification_renderer` 注册。
pub fn notification_renderer() -> NotificationRenderer {
    NotificationTheme::new().renderer()
}

/// 区域与单条通知都带 `data-livecell-key`：morph 按 key 复用节点，已经在读秒的通知不会因为列表里新增一条就被替换掉重新计时。
fn region(role: &str, live: &str) -> HtmlSection {
    HtmlSection::new()
        .class(ElementKind::NOTIFICATION_REGION.default_classes())
        .data("livecell-key", format!("notifications:{role}"))
        .role(role)
        .aria("live", live)
}

/// 没有 id 就不挂计时器：到点后的关闭指令要拿 id 当入参，发不出去的计时器只会白转。
fn timer(item: HtmlDiv, id: &str, payload: &NotificationPayload) -> HtmlDiv {
    if payload.duration.auto_dismiss().is_none() || id.is_empty() {
        return item;
    }
    let milliseconds = payload.duration.wire();
    item.attr(
        "x-data",
        format!("kxedNotification({{ms: {milliseconds}}})"),
    )
    .attr("x-on:mouseenter", "stop()")
    .attr("x-on:mouseleave", "start()")
    .attr("x-on:focusin", "stop()")
    .attr("x-on:focusout", "start()")
}

/// 图标与动作是服务端自己渲染好的 HTML，转义在产出时已经做过，这里按可信内容原样输出。
fn content(payload: &NotificationPayload) -> Html {
    let mut text = HtmlDiv::new().class(ElementKind::NOTIFICATION_CONTENT.default_classes());
    if !payload.title.is_empty() {
        text = text.child(paragraph(ElementKind::NOTIFICATION_TITLE, &payload.title));
    }
    if let Some(body) = &payload.body {
        text = text.child(paragraph(ElementKind::NOTIFICATION_BODY, body));
    }
    if !payload.actions.is_empty() {
        let mut actions = HtmlDiv::new().class(ElementKind::NOTIFICATION_ACTIONS.default_classes());
        for action in &payload.actions {
            actions = actions.child(Html::dangerously_from_raw(action));
        }
        text = text.child(actions.to_html());
    }
    let mut main = HtmlDiv::new().class(ElementKind::NOTIFICATION_MAIN.default_classes());
    if let Some(icon) = &payload.icon {
        main = main.child(
            HtmlSpan::new()
                .class(ElementKind::NOTIFICATION_ICON.default_classes())
                .aria("hidden", "true")
                .child(Html::dangerously_from_raw(icon))
                .to_html(),
        );
    }
    main.child(text.to_html()).to_html()
}

fn paragraph(kind: ElementKind, value: &str) -> Html {
    HtmlP::new()
        .class(kind.default_classes())
        .child(Html::text(value))
        .to_html()
}

/// id 进 key 与参数前收敛到字母数字。runtime 产出的 id 本来就是十六进制串，写死字符集后 morph key 与关闭参数都不会混进别的字符。
fn safe_id(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}

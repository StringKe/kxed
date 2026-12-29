//! 通知列表的渲染。产出的结构接在 runtime 的 `livecell-notifications` 槽位里，关闭仍走 runtime 已有的 `$notifications.close` 目标，schema 层不引入第二条通知协议。

use super::duration::NotificationDuration;
use super::payload::{NotificationPayload, decode};
use super::position::NotificationPosition;
use super::style::NOTIFICATION_STYLE;
use crate::hooks::{HookAmbient, HookPayload, OverlayHook, RenderHookRegistry, RenderHookRuntime};
use crate::sdui::schema::ElementKind;
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_style, render_to_string,
};
use crate::{Language, NotificationRecord, NotificationRenderer, PageLanguage, RenderCtx};
use serde_json::json;
use std::sync::Arc;

/// `kxedNotification` 到点后点击带这个标记的关闭键，自动关闭与手动关闭发出的报文完全一致。
const DISMISS_MARKER: &str = "kxed-notification-dismiss";
const CLOSE_KEY: &str = "sdui-notification-close";

/// 同时显示的通知条数。
pub const DEFAULT_NOTIFICATION_LIMIT: usize = 5;

/// 通知列表的渲染配置。关闭键的可访问名默认按 `Builtin::text` 的顺序取；同时显示的条数与默认位置可调，其余外观全部由 `ElementKind` 槽位与样式表决定。
#[derive(Clone, Debug)]
pub struct NotificationTheme {
    close_label: Option<String>,
    limit: usize,
    position: NotificationPosition,
    render_hooks: Option<Arc<RenderHookRegistry>>,
}

impl NotificationTheme {
    pub fn new() -> Self {
        Self {
            close_label: None,
            limit: DEFAULT_NOTIFICATION_LIMIT,
            position: NotificationPosition::default(),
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

    /// 通知的默认位置，缺省右上角；单条通知可用 `Notification::position` 覆盖。runtime 自建的提示（保存失败、复制结果等）也显示在这里。
    pub fn position(mut self, position: NotificationPosition) -> Self {
        self.position = position;
        self
    }

    /// 脱离 runtime 按英文渲染，等同 `render_localized(notifications, &Language::default(), sink)`。
    pub fn render(&self, notifications: &[NotificationRecord], sink: &mut RenderSink<'_>) {
        self.render_localized(notifications, &Language::default(), sink);
    }

    pub fn render_to_string(&self, notifications: &[NotificationRecord]) -> String {
        render_to_string(|sink| self.render(notifications, sink))
    }

    /// 每个位置的两个 live region 始终渲染，哪怕当前没有通知：读屏只播报已存在区域内部的变化，区域跟内容一起插入等于不播报。空区域没有子元素，因此也不占高度。
    pub fn render_localized(
        &self,
        notifications: &[NotificationRecord],
        page: &impl PageLanguage,
        sink: &mut RenderSink<'_>,
    ) {
        if let Some(registry) = &self.render_hooks
            && has_notification_hooks(registry)
        {
            let hook_ctx = RenderCtx::new("notifications", 0)
                .with_locale(page.locale(), page.catalog())
                .with_hook_runtime(RenderHookRuntime::new(registry, HookAmbient::new()));
            self.render_inner(notifications, page, Some(&hook_ctx), sink);
            return;
        }
        self.render_inner(notifications, page, None, sink);
    }

    pub fn render_with_ctx(
        &self,
        notifications: &[NotificationRecord],
        ctx: &RenderCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if ctx.hook_runtime().is_some() {
            self.render_inner(notifications, ctx, Some(ctx), sink);
            return;
        }
        if let Some(registry) = &self.render_hooks
            && has_notification_hooks(registry)
        {
            let attached =
                ctx.with_hook_runtime(RenderHookRuntime::new(registry, HookAmbient::new()));
            self.render_inner(notifications, ctx, Some(&attached), sink);
            return;
        }
        self.render_inner(notifications, ctx, None, sink);
    }

    fn render_inner(
        &self,
        notifications: &[NotificationRecord],
        page: &impl PageLanguage,
        hook_ctx: Option<&RenderCtx<'_>>,
        sink: &mut RenderSink<'_>,
    ) {
        let close_label = match &self.close_label {
            Some(label) => label.clone(),
            None => crate::sdui::i18n::builtin().text(page, CLOSE_KEY),
        };
        if let Some(rc) = hook_ctx {
            rc.render_hook_to(
                OverlayHook::NotificationListBefore,
                HookPayload::Notification {
                    id: None,
                    level: "",
                },
                sink,
            );
        }
        let decoded: Vec<(&NotificationRecord, NotificationPayload)> = notifications
            .iter()
            .take(self.limit)
            .map(|record| (record, decode(&record.message)))
            .collect();

        let write_stack = |position: NotificationPosition, key: &str, sink: &mut RenderSink<'_>| {
            let items = |assertive: bool| {
                let (decoded, close_label) = (&decoded, &close_label);
                Lazy::new(move |sink: &mut RenderSink<'_>| {
                    for (record, payload) in decoded {
                        if payload.assertive == assertive
                            && payload.position.unwrap_or(self.position) == position
                        {
                            write_item(record, payload, close_label, hook_ctx, sink);
                        }
                    }
                })
            };
            let (alert_items, status_items) = (items(true), items(false));
            let alert_attrs = region_attrs(key, "alert", "assertive");
            let status_attrs = region_attrs(key, "status", "polite");
            crate::view! {
                <div class={ElementKind::NOTIFICATION_LIST.default_classes()} data-position={position.token()} data-livecell-key={key}>
                    <section ..alert_attrs>{alert_items}</section>
                    <section ..status_attrs>{status_items}</section>
                </div>
            }
            .render_to(sink);
        };
        // 默认位置的栈排第一：runtime 把自建的提示挂进页面上第一个通知栈。
        write_stack(self.position, "notifications", sink);
        for position in NotificationPosition::ALL {
            if position != self.position {
                write_stack(
                    position,
                    &format!("notifications:{}", position.token()),
                    sink,
                );
            }
        }

        push_style(sink, NOTIFICATION_STYLE);
        // 动作按钮以封存的 HTML 字符串进载荷，带不上自己的资产；它们的 Tooltip 样式由通知列表带上。
        push_style(sink, crate::sdui::overlay::overlay_style());
    }

    /// 关闭键文案按通知所在 page 的 locale 与应用目录取。
    pub fn renderer(self) -> NotificationRenderer {
        NotificationRenderer::new_localized(move |notifications, language, sink| {
            self.render_localized(notifications, language, sink);
        })
    }
}

fn accessible_name(payload: &NotificationPayload) -> &str {
    match payload.body.as_deref() {
        Some(body) if payload.title.is_empty() => body,
        _ => &payload.title,
    }
}

/// 两个子元素的顺序就是 `.kxed-notification` 两列网格的顺序：正文占第一列，关闭键占第二列。
fn write_item(
    record: &NotificationRecord,
    payload: &NotificationPayload,
    close_label: &str,
    hook_ctx: Option<&RenderCtx<'_>>,
    sink: &mut RenderSink<'_>,
) {
    let id = safe_id(&record.id);
    let mut attrs = AttrBag::new()
        .class(ElementKind::NOTIFICATION.default_classes())
        .data("livecell-key", format!("notification:{id}"))
        .data("notification-id", &record.id)
        .data("level", &record.level)
        .data("read", record.read.to_string())
        // F6 把焦点放在通知本身上，名称取标题，没有标题时取正文。
        .role("group")
        .aria("label", accessible_name(payload))
        .attr("tabindex", "-1");
    if let Some(color) = &payload.color {
        attrs = attrs.class(color);
    }
    for class in &payload.classes {
        attrs = attrs.class(class);
    }
    attrs = with_timer(attrs, &id, payload, sink);

    let body = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_content(payload, sink);
        if let Some(rc) = hook_ctx {
            rc.render_hook_to(
                OverlayHook::NotificationItemAfter,
                HookPayload::Notification {
                    id: Some(&record.id),
                    level: &record.level,
                },
                sink,
            );
        }
        if !id.is_empty() {
            write_close_button(&id, close_label, sink);
        }
    });
    crate::view! {
        <div ..attrs>{body}</div>
    }
    .render_to(sink);
}

fn has_notification_hooks(registry: &RenderHookRegistry) -> bool {
    registry.has_slot(&OverlayHook::NotificationListBefore.into())
        || registry.has_slot(&OverlayHook::NotificationItemAfter.into())
}

fn write_close_button(id: &str, label: &str, sink: &mut RenderSink<'_>) {
    let extra = AttrBag::new()
        .class(ElementKind::NOTIFICATION_CLOSE.default_classes())
        .data(DISMISS_MARKER, "")
        .data("livecell-click", "$notifications.close")
        .data("livecell-params", json!([{ "id": id }]).to_string());
    crate::sdui::close_button(
        label,
        crate::sdui::Size::Md,
        crate::sdui::CloseVariant::Subtle,
        extra,
    )
    .render_to(sink);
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
fn region_attrs(stack: &str, role: &str, live: &str) -> AttrBag {
    AttrBag::new()
        .class(ElementKind::NOTIFICATION_REGION.default_classes())
        // 两种 role 隐含 atomic，不关掉的话每来一条都把旧通知重念一遍。
        .aria("atomic", "false")
        .role(role)
        .aria("live", live)
        .data("livecell-key", format!("{stack}:{role}"))
}

/// 没有 id 就不挂计时器：到点后的关闭指令要拿 id 当入参，发不出去的计时器只会白转。
fn with_timer(
    attrs: AttrBag,
    id: &str,
    payload: &NotificationPayload,
    sink: &mut RenderSink<'_>,
) -> AttrBag {
    // 带操作的通知常驻：操作随通知一起消失，读得慢或用键盘的人就来不及点。
    if payload.duration.auto_dismiss().is_none() || !payload.actions.is_empty() || id.is_empty() {
        return attrs;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    let milliseconds = payload
        .duration
        .wire()
        .max(NotificationDuration::After(NotificationDuration::DEFAULT).wire());
    attrs.attr(
        "x-data",
        format!("kxedNotification({{ms: {milliseconds}}})"),
    )
}

/// 图标与动作是服务端自己渲染好的 HTML，转义在产出时已经做过，这里按可信内容原样输出。
fn write_content(payload: &NotificationPayload, sink: &mut RenderSink<'_>) {
    let actions = Lazy::new(|sink: &mut RenderSink<'_>| {
        for action in &payload.actions {
            sink.buf.push_raw(action);
        }
    });
    let actions_ref = &actions;
    let icon = payload.icon.as_deref();
    let title = payload.title.as_str();
    let body = payload.body.as_deref();
    let has_actions = !payload.actions.is_empty();
    crate::view! {
        <div class={ElementKind::NOTIFICATION_MAIN.default_classes()}>
            @if let Some(icon) = icon {
                <span class={ElementKind::NOTIFICATION_ICON.default_classes()} aria-hidden="true">
                    {PreEscaped(icon)}
                </span>
            }
            <div class={ElementKind::NOTIFICATION_CONTENT.default_classes()}>
                @if !title.is_empty() {
                    <p class={ElementKind::NOTIFICATION_TITLE.default_classes()}>{title}</p>
                }
                @if let Some(body) = body {
                    <p class={ElementKind::NOTIFICATION_BODY.default_classes()}>{body}</p>
                }
                @if has_actions {
                    <div class={ElementKind::NOTIFICATION_ACTIONS.default_classes()}>{actions_ref}</div>
                }
            </div>
        </div>
    }
    .render_to(sink);
}

/// id 进 key 与参数前收敛到字母数字。runtime 产出的 id 本来就是十六进制串，写死字符集后 morph key 与关闭参数都不会混进别的字符。
fn safe_id(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}

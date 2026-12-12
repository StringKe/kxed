//! 通知列表的渲染。产出的结构接在 runtime 的 `livecell-notifications` 槽位里，关闭仍走 runtime 已有的 `$notifications.close` 目标，schema 层不引入第二条通知协议。

use super::payload::{decode, NotificationPayload};
use super::style::NOTIFICATION_STYLE;
use crate::hooks::{HookAmbient, HookPayload, OverlayHook, RenderHookRegistry, RenderHookRuntime};
use crate::sdui::schema::ElementKind;
use crate::sdui::{push_style, render_to_string, write_el, AttrBag, AttrBagExt, RenderSink};
use crate::{Language, NotificationRecord, NotificationRenderer, PageLanguage, RenderCtx};
use serde_json::json;
use std::sync::Arc;

/// `kxedNotification` 到点后点击带这个标记的关闭键，自动关闭与手动关闭发出的报文完全一致。
const DISMISS_MARKER: &str = "kxed-notification-dismiss";
const CLOSE_KEY: &str = "sdui-notification-close";
const CLOSE_ICON_SVG: &str = "<span class=\"kxed-close-icon\" aria-hidden=\"true\"><svg viewBox=\"0 0 24 24\" width=\"16\" height=\"16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M18 6 6 18\"/><path d=\"m6 6 12 12\"/></svg></span>";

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

    /// 脱离 runtime 按英文渲染，等同 `render_localized(notifications, &Language::default(), sink)`。
    pub fn render(&self, notifications: &[NotificationRecord], sink: &mut RenderSink<'_>) {
        self.render_localized(notifications, &Language::default(), sink);
    }

    pub fn render_to_string(&self, notifications: &[NotificationRecord]) -> String {
        render_to_string(|sink| self.render(notifications, sink))
    }

    /// 两个 live region 始终渲染，哪怕当前没有通知：读屏只播报已存在区域内部的变化，区域跟内容一起插入等于不播报。空区域没有子元素，因此也不占高度。
    pub fn render_localized(
        &self,
        notifications: &[NotificationRecord],
        page: &impl PageLanguage,
        sink: &mut RenderSink<'_>,
    ) {
        if let Some(registry) = &self.render_hooks {
            if has_notification_hooks(registry) {
                let hook_ctx = RenderCtx::new("notifications", 0)
                    .with_locale(page.locale(), page.catalog())
                    .with_hook_runtime(RenderHookRuntime::new(registry, HookAmbient::new()));
                self.render_inner(notifications, page, Some(&hook_ctx), sink);
                return;
            }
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
        if let Some(registry) = &self.render_hooks {
            if has_notification_hooks(registry) {
                let attached =
                    ctx.with_hook_runtime(RenderHookRuntime::new(registry, HookAmbient::new()));
                self.render_inner(notifications, ctx, Some(&attached), sink);
                return;
            }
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

        let list_attrs = AttrBag::new()
            .class(ElementKind::NOTIFICATION_LIST.default_classes())
            .data("livecell-key", "notifications");
        let alert_attrs = region_attrs("alert", "assertive");
        let status_attrs = region_attrs("status", "polite");

        write_el(sink, "div", &list_attrs, |sink| {
            write_el(sink, "section", &alert_attrs, |sink| {
                for (record, payload) in &decoded {
                    if payload.assertive {
                        write_item(record, payload, &close_label, hook_ctx, sink);
                    }
                }
            });
            write_el(sink, "section", &status_attrs, |sink| {
                for (record, payload) in &decoded {
                    if !payload.assertive {
                        write_item(record, payload, &close_label, hook_ctx, sink);
                    }
                }
            });
        });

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
        .data("read", record.read.to_string());
    if let Some(color) = &payload.color {
        attrs = attrs.class(color);
    }
    for class in &payload.classes {
        attrs = attrs.class(class);
    }
    attrs = with_timer(attrs, &id, payload);

    write_el(sink, "div", &attrs, |sink| {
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
}

fn has_notification_hooks(registry: &RenderHookRegistry) -> bool {
    registry.has_slot(&OverlayHook::NotificationListBefore.into())
        || registry.has_slot(&OverlayHook::NotificationItemAfter.into())
}

fn write_close_button(id: &str, label: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .attr("type", "button")
        .class(ElementKind::NOTIFICATION_CLOSE.default_classes())
        .data(DISMISS_MARKER, "")
        .aria("label", label)
        .data("livecell-click", "$notifications.close")
        .data("livecell-params", json!([{ "id": id }]).to_string());
    let span_attrs = AttrBag::new().aria("hidden", "true");
    write_el(sink, "button", &attrs, |sink| {
        write_el(sink, "span", &span_attrs, |sink| {
            sink.buf.push_static(CLOSE_ICON_SVG);
        });
    });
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
fn region_attrs(role: &str, live: &str) -> AttrBag {
    AttrBag::new()
        .class(ElementKind::NOTIFICATION_REGION.default_classes())
        .role(role)
        .aria("live", live)
        .data("livecell-key", format!("notifications:{role}"))
}

/// 没有 id 就不挂计时器：到点后的关闭指令要拿 id 当入参，发不出去的计时器只会白转。
fn with_timer(attrs: AttrBag, id: &str, payload: &NotificationPayload) -> AttrBag {
    if payload.duration.auto_dismiss().is_none() || id.is_empty() {
        return attrs;
    }
    let milliseconds = payload.duration.wire();
    attrs
        .attr("x-data", format!("kxedNotification({{ms: {milliseconds}}})"))
        .attr("x-on:mouseenter", "stop()")
        .attr("x-on:mouseleave", "start()")
        .attr("x-on:focusin", "stop()")
        .attr("x-on:focusout", "start()")
}

/// 图标与动作是服务端自己渲染好的 HTML，转义在产出时已经做过，这里按可信内容原样输出。
fn write_content(payload: &NotificationPayload, sink: &mut RenderSink<'_>) {
    let main_attrs = AttrBag::new().class(ElementKind::NOTIFICATION_MAIN.default_classes());
    write_el(sink, "div", &main_attrs, |sink| {
        if let Some(icon) = &payload.icon {
            let icon_attrs = AttrBag::new()
                .class(ElementKind::NOTIFICATION_ICON.default_classes())
                .aria("hidden", "true");
            write_el(sink, "span", &icon_attrs, |sink| {
                sink.buf.push_raw(icon);
            });
        }
        let text_attrs = AttrBag::new().class(ElementKind::NOTIFICATION_CONTENT.default_classes());
        write_el(sink, "div", &text_attrs, |sink| {
            if !payload.title.is_empty() {
                write_paragraph(ElementKind::NOTIFICATION_TITLE, &payload.title, sink);
            }
            if let Some(body) = &payload.body {
                write_paragraph(ElementKind::NOTIFICATION_BODY, body, sink);
            }
            if !payload.actions.is_empty() {
                let actions_attrs =
                    AttrBag::new().class(ElementKind::NOTIFICATION_ACTIONS.default_classes());
                write_el(sink, "div", &actions_attrs, |sink| {
                    for action in &payload.actions {
                        sink.buf.push_raw(action);
                    }
                });
            }
        });
    });
}

fn write_paragraph(kind: ElementKind, value: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new().class(kind.default_classes());
    write_el(sink, "p", &attrs, |sink| {
        sink.buf.push_escaped(value);
    });
}

/// id 进 key 与参数前收敛到字母数字。runtime 产出的 id 本来就是十六进制串，写死字符集后 morph key 与关闭参数都不会混进别的字符。
fn safe_id(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}

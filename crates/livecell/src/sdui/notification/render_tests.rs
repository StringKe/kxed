use super::{Notification, NotificationTheme};
use crate::hooks::{
    HookAmbient, HookPayload, OverlayHook, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime,
};
use crate::sdui::{Html, RenderCtx};
use crate::{Language, NotificationRecord};
use std::sync::Arc;

fn sample_records() -> Vec<NotificationRecord> {
    let notice = Notification::success("Saved").body("Order updated");
    vec![NotificationRecord {
        id: "n1".to_string(),
        level: notice.level_name().to_string(),
        message: notice.message(),
        read: false,
    }]
}

#[test]
fn notification_theme_renders_list_before_and_item_after_hooks() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        OverlayHook::NotificationListBefore,
        |ctx| {
            let (id, level) = match ctx.payload() {
                HookPayload::Notification { id, level } => (id.unwrap_or("none"), *level),
                _ => ("wrong", "wrong"),
            };
            Html::text(&format!("[notif-list-before:{id}:{level}]"))
        },
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::NotificationItemAfter,
        |ctx| {
            let (id, level) = match ctx.payload() {
                HookPayload::Notification { id, level } => (id.unwrap_or("none"), *level),
                _ => ("wrong", "wrong"),
            };
            Html::text(&format!("[notif-item-after:{id}:{level}]"))
        },
    ));

    let records = sample_records();
    let theme = NotificationTheme::new().with_render_hooks(Arc::new(registry));
    let html = theme
        .render_localized(&records, &Language::default())
        .into_string();

    let list_before = html
        .find("[notif-list-before:none:]")
        .expect("NotificationListBefore");
    let list_open = html
        .find("data-livecell-key=\"notifications\"")
        .expect("notification list container");
    let content_at = html.find("Order updated").expect("notification content");
    let item_after = html
        .find("[notif-item-after:n1:success]")
        .expect("NotificationItemAfter");
    let close_at = html
        .find("kxed-notification-dismiss")
        .expect("close button");

    assert!(
        list_before < list_open && content_at < item_after && item_after < close_at,
        "unexpected notification hook order: {html}"
    );
}

#[test]
fn notification_render_with_ctx_uses_runtime_hooks() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        OverlayHook::NotificationListBefore,
        |_| Html::text("[ctx-list-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::NotificationItemAfter,
        |_| Html::text("[ctx-item-after]"),
    ));

    let records = sample_records();
    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("notifications", 1).with_hook_runtime(runtime);
    let html = NotificationTheme::new()
        .render_with_ctx(&records, &ctx)
        .into_string();

    assert!(html.contains("[ctx-list-before]"), "{html}");
    assert!(html.contains("[ctx-item-after]"), "{html}");
}

#[test]
fn notification_produces_identical_dom_with_no_hooks() {
    let records = sample_records();
    let plain = NotificationTheme::new()
        .render_localized(&records, &Language::default())
        .into_string();

    let empty_registry = Arc::new(RenderHookRegistry::new());
    let with_empty_registry = NotificationTheme::new()
        .with_render_hooks(Arc::clone(&empty_registry))
        .render_localized(&records, &Language::default())
        .into_string();

    let runtime = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let ctx = RenderCtx::new("notifications", 1).with_hook_runtime(runtime);
    let with_empty_ctx = NotificationTheme::new()
        .render_with_ctx(&records, &ctx)
        .into_string();

    assert_eq!(plain, with_empty_registry);
    assert_eq!(plain, with_empty_ctx);
}

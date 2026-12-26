//! 组件事件里 `ctx.notify` 的提示只属于发起它的 page，同一 session 的其他标签页既收不到推送，重连时也看不到。

use super::connection::connect_attached;
use super::session::{Subscribed, message};
use super::*;
use crate::RenderSink;
use tokio::sync::broadcast::error::TryRecvError;

struct Navigator;

impl LiveComponent for Navigator {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        ctx.morph(
            "banner",
            crate::Lazy(|sink: &mut RenderSink<'_>| {
                sink.push_asset(crate::ViewAsset::StyleSheet {
                    href: "/banner.css".to_owned(),
                    integrity: None,
                });
                sink.buf.push_static("<strong>Moving</strong>");
            }),
        );
        ctx.notify("success", "moving");
        ctx.navigate("/b");
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        "Page A"
    }
}

fn has_notification(response: &ServerMessage, text: &str) -> bool {
    response.effects.iter().any(|effect| {
        matches!(effect, Effect::Morph { target, html } if target == "livecell-notifications" && html.contains(text))
    })
}

#[tokio::test]
async fn an_event_notification_stays_on_the_page_that_raised_it() {
    let runtime = LivecellRuntime::default();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let first = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let second = runtime
        .mount_in_session("/counter", None, viewer.clone(), Some(&first.session))
        .await
        .unwrap();
    let mut other = connect_attached(
        &runtime,
        message(&second, ClientKind::Connect, "connect-second"),
        &viewer,
    )
    .await;

    let response = runtime
        .handle(message(&first, ClientKind::Event, "notify"), &viewer)
        .await
        .unwrap();
    assert!(has_notification(&response, "updated"), "{response:?}");
    assert!(
        matches!(other.receiver.try_recv(), Err(TryRecvError::Empty)),
        "the other page receives no notification push"
    );

    runtime.disconnect(&second.session, &second.page);
    let reconnect = message(&second, ClientKind::Connect, "reconnect-second");
    let reconnected = connect_attached(&runtime, reconnect, &viewer).await;
    assert!(
        !has_notification(&reconnected.response, "updated"),
        "{:?}",
        reconnected.response
    );
}

#[tokio::test]
async fn a_navigation_notification_shows_only_on_the_new_page() {
    let runtime = LivecellRuntime::default();
    runtime.page("/a", || Navigator).unwrap();
    runtime.page("/b", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let first = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let second = runtime
        .mount_in_session("/b", None, viewer.clone(), Some(&first.session))
        .await
        .unwrap();
    let mut other = connect_attached(
        &runtime,
        message(&second, ClientKind::Connect, "connect-second"),
        &viewer,
    )
    .await;

    let navigated = runtime
        .handle(message(&first, ClientKind::Event, "go"), &viewer)
        .await
        .unwrap();
    assert_ne!(navigated.page, first.page, "{navigated:?}");
    assert!(has_notification(&navigated, "moving"), "{navigated:?}");
    assert!(
        navigated
            .assets
            .iter()
            .any(|asset| asset.key() == "style:remote:/banner.css")
    );
    assert!(
        matches!(other.receiver.try_recv(), Err(TryRecvError::Empty)),
        "the other page receives no notification push"
    );
}

#[cfg(feature = "sdui")]
#[tokio::test]
async fn event_read_and_close_deliver_the_visible_notification_timer() {
    use crate::sdui::{NotificationTheme, bundles::SDUI_COMPONENTS_SCRIPT};
    let runtime = LivecellRuntime::default();
    runtime.set_notification_renderer(NotificationTheme::new().limit(1).renderer());
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let first = runtime
        .notify_session(&mounted.session, "info", "first")
        .unwrap();
    let timer = crate::Assets::default()
        .scripts([SDUI_COMPONENTS_SCRIPT])
        .descriptors();
    for (revision, method, visible) in [
        (0, "notify", "first"),
        (1, "$notifications.read", "first"),
        (2, "$notifications.close", "updated"),
    ] {
        let mut command = message(&mounted, ClientKind::Event, method);
        command.revision = revision;
        command.calls[0].params = vec![serde_json::json!({"id": first.id})];
        let response = crate::with_region_patch_cap(true, runtime.handle(command, &viewer))
            .await
            .unwrap();
        assert!(response.error.is_none(), "{response:?}");
        assert!(has_notification(&response, visible), "{response:?}");
        assert!(has_notification(&response, "kxedNotification("));
        assert_eq!(
            response
                .assets
                .iter()
                .filter(|asset| **asset == timer[0])
                .count(),
            1,
            "{method}"
        );
    }
}

#[cfg(feature = "sdui")]
#[tokio::test]
async fn legacy_client_notification_filters_timer_script_without_dropping_notice() {
    use crate::sdui::{NotificationTheme, bundles::SDUI_COMPONENTS_SCRIPT};
    let runtime = LivecellRuntime::default();
    runtime.set_notification_renderer(NotificationTheme::new().limit(1).renderer());
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let first = runtime
        .notify_session(&mounted.session, "info", "first")
        .unwrap();
    let timer = crate::Assets::default()
        .scripts([SDUI_COMPONENTS_SCRIPT])
        .descriptors();
    for (revision, method, visible) in [
        (0, "notify", "first"),
        (1, "$notifications.read", "first"),
        (2, "$notifications.close", "updated"),
    ] {
        let mut command = message(&mounted, ClientKind::Event, method);
        command.revision = revision;
        command.calls[0].params = vec![serde_json::json!({"id": first.id})];
        let response = runtime.handle(command, &viewer).await.unwrap();
        assert!(response.error.is_none(), "{response:?}");
        assert!(has_notification(&response, visible), "{response:?}");
        assert!(!has_notification(&response, "Page updated"), "{response:?}");
        assert!(
            !has_notification(&response, "页面版本已更新"),
            "{response:?}"
        );
        assert_eq!(
            response
                .assets
                .iter()
                .filter(|asset| **asset == timer[0])
                .count(),
            0,
            "legacy client must not receive before_alpine timer script on {method}"
        );
    }
}

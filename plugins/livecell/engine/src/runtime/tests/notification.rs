use super::connection::connect_attached;
use super::session::{message, Subscribed};
use super::*;
use serde_json::json;
use std::time::{Duration, Instant};

#[tokio::test]
async fn notification_actions_render_each_target_page_visibility() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let first = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    let first_only = runtime
        .notify(&first.session, "info", "first only")
        .unwrap();
    let second = runtime
        .mount_in_session("/notifications", None, viewer.clone(), Some(&first.session))
        .await
        .unwrap();
    let shared = runtime.notify(&first.session, "success", "shared").unwrap();
    let mut first_connection = connect_attached(
        &runtime,
        message(&first, ClientKind::Connect, "connect-first"),
        &viewer,
    )
    .await;

    let mut close = message(&second, ClientKind::Event, "$notifications.close");
    close.calls[0].params = vec![json!({"id": shared.id.clone()})];
    let response = runtime.handle(close, &viewer).await.unwrap();
    assert_eq!(response.returns, [serde_json::Value::Null]);
    assert!(
        matches!(&response.effects[0], Effect::Morph { html, .. } if !html.contains(&first_only.id))
    );
    let push = first_connection.receiver.recv().await.unwrap();
    assert!(push.applies_to(&first.page));
    assert!(
        matches!(push.effect(), Some(Effect::Morph { html, .. }) if html.contains(&first_only.id) && !html.contains(&shared.id))
    );
}

#[tokio::test]
async fn a_panicking_notification_renderer_fails_one_call_without_poisoning_the_runtime() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    runtime.notification_renderer(crate::NotificationRenderer::new(|notifications| {
        assert!(notifications.iter().all(|item| item.message != "boom"));
        Html::text("notifications")
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();

    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        runtime.notify(&mounted.session, "info", "boom")
    }));
    assert!(
        matches!(outcome, Ok(Err(RuntimeError::Component(_)))),
        "{outcome:?}"
    );

    runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .expect("the runtime keeps mounting after a renderer panic");
    runtime
        .notify(&mounted.session, "info", "fine")
        .expect("the session keeps accepting notifications");
}

#[tokio::test]
async fn synchronous_notify_and_broadcast_skip_an_expired_page() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        resume_ttl: Duration::from_millis(5),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/notifications", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    let mut connected = connect_attached(
        &runtime,
        message(&mounted, ClientKind::Connect, "connect-expiring"),
        &viewer,
    )
    .await;
    runtime.disconnect(&mounted.session, &mounted.page);
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&mounted.session)
        .unwrap()
        .pages
        .get_mut(&mounted.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_millis(10);

    assert_eq!(
        runtime
            .broadcast(Effect::Event {
                name: "expired:broadcast".to_string(),
                payload: json!({}),
            })
            .unwrap(),
        0
    );
    runtime.notify(&mounted.session, "info", "expired").unwrap();
    assert!(matches!(
        connected.receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

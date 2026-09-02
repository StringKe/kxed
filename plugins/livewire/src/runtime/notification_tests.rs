use super::session_tests::{message, Subscribed};
use super::*;
use serde_json::json;
use std::time::{Duration, Instant};

#[tokio::test]
async fn notification_actions_render_each_target_page_visibility() {
    let runtime = LivewireRuntime::default();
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
    let mut first_connection = runtime
        .connect(
            message(&first, ClientKind::Connect, "connect-first"),
            &viewer,
        )
        .await
        .unwrap();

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
        matches!(push.effect(), Effect::Morph { html, .. } if html.contains(&first_only.id) && !html.contains(&shared.id))
    );
}

#[tokio::test]
async fn synchronous_notify_and_broadcast_skip_an_expired_page() {
    let runtime = LivewireRuntime::try_new(LivewireLimits {
        resume_ttl: Duration::from_millis(5),
        ..LivewireLimits::default()
    })
    .unwrap();
    runtime.page("/notifications", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    let mut connected = runtime
        .connect(
            message(&mounted, ClientKind::Connect, "connect-expiring"),
            &viewer,
        )
        .await
        .unwrap();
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

use super::connection::connect_attached;
use super::session::{message, Subscribed};
use super::*;
use serde_json::json;

fn retained(runtime: &LivecellRuntime, session: &str) -> usize {
    runtime
        .inner
        .sessions
        .read()
        .unwrap()
        .get(session)
        .unwrap()
        .channel
        .retained
        .load(Ordering::Acquire)
}

fn drain(connection: &mut ConnectedPage) -> Vec<SessionPush> {
    let mut received = Vec::new();
    while let Ok(push) = connection.receiver.try_recv() {
        received.push(push);
    }
    received
}

#[tokio::test]
async fn an_unread_session_channel_switches_to_a_lagged_marker_at_the_byte_budget() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_session_push_bytes: 64 * 1024,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let mut connected = connect_attached(
        &runtime,
        message(&mounted, ClientKind::Connect, "connect"),
        &viewer,
    )
    .await;
    let morph = |label: &str| {
        Html::dangerously_from_raw(format!("<div>{label}{}</div>", "x".repeat(30 * 1024)))
    };
    for label in ["first", "second", "third"] {
        runtime
            .realtime("public:counters", "region", morph(label))
            .await
            .unwrap();
    }
    assert!(retained(&runtime, &mounted.session) <= 64 * 1024);
    assert_eq!(runtime.metrics_snapshot().session_push_lag_total, 1);

    let received = drain(&mut connected);
    assert_eq!(received.len(), 3);
    assert!(received[..2].iter().all(|push| !push.is_lagged()));
    assert!(received[2].is_lagged());
    assert!(received[2].applies_to(&mounted.page));
    assert!(received[2].effect().is_none());
    drop(received);
    assert_eq!(retained(&runtime, &mounted.session), 0);

    assert_eq!(
        runtime
            .realtime("public:counters", "region", morph("fourth"))
            .await
            .unwrap(),
        1
    );
    let received = drain(&mut connected);
    assert_eq!(received.len(), 1);
    assert!(
        matches!(received[0].effect(), Some(Effect::Morph { html, .. }) if html.contains("fourth"))
    );
    assert_eq!(runtime.metrics_snapshot().session_push_lag_total, 1);
}

#[tokio::test]
async fn an_empty_session_channel_always_admits_one_push_over_the_budget() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_session_push_bytes: 1024,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let mut connected = connect_attached(
        &runtime,
        message(&mounted, ClientKind::Connect, "connect"),
        &viewer,
    )
    .await;
    let html = Html::dangerously_from_raw(format!("<div>{}</div>", "x".repeat(4096)));
    runtime
        .realtime("public:counters", "region", html)
        .await
        .unwrap();
    let received = drain(&mut connected);
    assert_eq!(received.len(), 1);
    assert!(!received[0].is_lagged());
}

#[tokio::test]
async fn one_push_shares_a_single_delivery_across_sessions() {
    let runtime = LivecellRuntime::default();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mut connections = Vec::new();
    for event in ["connect-first", "connect-second"] {
        let mounted = runtime
            .mount("/counter", None, viewer.clone())
            .await
            .unwrap();
        connections.push(
            connect_attached(
                &runtime,
                message(&mounted, ClientKind::Connect, event),
                &viewer,
            )
            .await,
        );
    }
    assert_ne!(connections[0].session, connections[1].session);
    let pushed = Effect::Event {
        name: "counter:pushed".to_string(),
        payload: json!({}),
    };
    assert_eq!(
        runtime.broadcast("public:counters", pushed).await.unwrap(),
        2
    );
    let first = connections[0].receiver.recv().await.unwrap();
    let second = connections[1].receiver.recv().await.unwrap();
    assert!(Arc::ptr_eq(
        first.delivery().unwrap(),
        second.delivery().unwrap()
    ));
}

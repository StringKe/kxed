use super::connection_tests::connect_attached;
use super::session_tests::{message, Subscribed};
use super::*;
use serde_json::json;

async fn next_push(connection: &mut ConnectedPage) -> Effect {
    loop {
        let push = connection.receiver.recv().await.unwrap();
        if push.applies_to(&connection.page) {
            return push.effect();
        }
    }
}

#[tokio::test]
async fn topic_push_targets_open_subscribers_and_drop_unsubscribes() {
    let runtime = LivewireRuntime::default();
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
    let pushed = Effect::Event {
        name: "counter:pushed".to_string(),
        payload: json!({}),
    };
    assert_eq!(
        runtime
            .push("public:counters", pushed.clone())
            .await
            .unwrap(),
        1
    );
    assert!(connected
        .receiver
        .recv()
        .await
        .unwrap()
        .applies_to(&mounted.page));
    runtime.drop_page(&mounted.page).await.unwrap();
    assert_eq!(runtime.push("public:counters", pushed).await.unwrap(), 0);
}

#[tokio::test]
async fn server_notify_realtime_and_broadcast_reach_all_matching_pages() {
    let runtime = LivewireRuntime::default();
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
    let mut first_connection = connect_attached(
        &runtime,
        message(&first, ClientKind::Connect, "connect-first"),
        &viewer,
    )
    .await;
    let mut second_connection = connect_attached(
        &runtime,
        message(&second, ClientKind::Connect, "connect-second"),
        &viewer,
    )
    .await;

    let notification = runtime.notify(&first.session, "success", "saved").unwrap();
    for connection in [&mut first_connection, &mut second_connection] {
        assert!(
            matches!(next_push(connection).await, Effect::Morph { html, .. } if html.contains(&notification.id))
        );
    }
    assert_eq!(
        runtime
            .realtime(
                "public:counters",
                "counter-region",
                Html::trusted("<div>live</div>")
            )
            .await
            .unwrap(),
        2
    );
    for connection in [&mut first_connection, &mut second_connection] {
        assert!(
            matches!(next_push(connection).await, Effect::Morph { target, html } if target == "counter-region" && html.contains("live"))
        );
    }
    assert_eq!(
        runtime
            .broadcast(Effect::Event {
                name: "system:refresh".to_string(),
                payload: json!({})
            })
            .unwrap(),
        2
    );
    for connection in [&mut first_connection, &mut second_connection] {
        assert!(
            matches!(next_push(connection).await, Effect::Event { name, .. } if name == "system:refresh")
        );
    }
}

#[tokio::test]
async fn topic_push_waits_for_a_busy_page_instead_of_dropping_it() {
    let runtime = LivewireRuntime::default();
    runtime.page("/counter", || Subscribed).unwrap();
    let mounted = runtime
        .mount("/counter", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let page = runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(&mounted.page)
        .unwrap()
        .clone();
    let guard = page.lock().await;
    let pushing = tokio::spawn({
        let runtime = runtime.clone();
        async move {
            runtime
                .push(
                    "public:counters",
                    Effect::Event {
                        name: "counter:pushed".to_string(),
                        payload: json!({}),
                    },
                )
                .await
        }
    });
    tokio::task::yield_now().await;
    assert!(!pushing.is_finished());
    drop(guard);
    assert_eq!(pushing.await.unwrap().unwrap(), 1);
}

use super::connection::connect_attached;
use super::session::{message, Subscribed};
use super::*;
use serde_json::json;

async fn next_push(connection: &mut ConnectedPage) -> Effect {
    loop {
        let push = connection.receiver.recv().await.unwrap();
        if push.applies_to(&connection.page) {
            return push.effect().unwrap();
        }
    }
}

#[tokio::test]
async fn topic_push_targets_open_subscribers_and_drop_unsubscribes() {
    let runtime = LivecellRuntime::default();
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
                Html::dangerously_from_raw("<div>live</div>")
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

/// 在自身 event handler 里向自己订阅的 topic 广播：push 不能等待 handler 正持有的页锁。
struct Broadcaster(Arc<std::sync::OnceLock<LivecellRuntime>>);

impl LiveComponent for Broadcaster {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> crate::ComponentFuture<'a> {
        context.subscribe("public:room");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        let runtime = self.0.get().expect("runtime installed").clone();
        Box::pin(async move {
            let effect = Effect::Event {
                name: "room:message".to_string(),
                payload: json!({}),
            };
            let delivered = runtime
                .push("public:room", effect)
                .await
                .map_err(crate::LiveError::internal)?;
            context.return_value(delivered);
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw("<div></div>")
    }
}

#[tokio::test]
async fn a_handler_can_push_to_a_topic_its_own_page_subscribes_to() {
    let runtime = LivecellRuntime::default();
    let slot = Arc::new(std::sync::OnceLock::new());
    slot.set(runtime.clone()).ok();
    runtime
        .page("/room", move || Broadcaster(slot.clone()))
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/room", None, viewer.clone()).await.unwrap();
    let handling = tokio::spawn({
        let runtime = runtime.clone();
        let message = message(&mounted, ClientKind::Event, "send");
        async move { runtime.handle(message, &viewer).await }
    });
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    assert!(
        handling.is_finished(),
        "push inside the handler deadlocked on its own page"
    );
    assert_eq!(handling.await.unwrap().unwrap().returns, vec![json!(1)]);
}

#[tokio::test]
async fn topic_push_reaches_a_busy_page_without_waiting_for_its_lock() {
    let runtime = LivecellRuntime::default();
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
    let _busy = page.lock().await;
    let delivered = runtime
        .push(
            "public:counters",
            Effect::Event {
                name: "counter:pushed".to_string(),
                payload: json!({}),
            },
        )
        .await
        .unwrap();
    assert_eq!(delivered, 1);
}

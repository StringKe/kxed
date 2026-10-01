use super::connection::connect_attached;
use super::*;
use crate::{ComponentCall, ComponentFuture, Html};
use serde_json::json;
use std::time::Duration;

pub(super) struct Subscribed;

impl LiveComponent for Subscribed {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:counters");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            context.notify("success", "updated");
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::trusted("<div></div>")
    }
}

pub(super) fn message(mounted: &MountedPage, kind: ClientKind, target: &str) -> ClientMessage {
    let calls = if kind == ClientKind::Event {
        vec![ComponentCall {
            method: target.to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }]
    } else {
        Vec::new()
    };
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: format!("{target}-1"),
        kind,
        target: target.to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls,
    }
}

#[tokio::test]
async fn notification_mailbox_survives_pages_in_the_same_session() {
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
    let response = runtime
        .handle(message(&first, ClientKind::Event, "notify"), &viewer)
        .await
        .unwrap();
    let id = match &response.effects[1] {
        Effect::Morph { target, html } if target == "livecell-notifications" => html
            .split_once("data-notification-id=\"")
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0
            .to_string(),
        effect => panic!("expected notification, got {effect:?}"),
    };
    let connected = connect_attached(
        &runtime,
        message(&second, ClientKind::Connect, "connect"),
        &viewer,
    )
    .await;
    assert!(
        matches!(&connected.response.effects[0], Effect::Morph { html, .. } if html.contains(&id))
    );
    let mut read = message(&second, ClientKind::Event, "$notifications.read");
    read.calls[0].params = vec![json!({"id": id})];
    let read = runtime.handle(read, &viewer).await.unwrap();
    assert!(
        matches!(&read.effects[0], Effect::Morph { html, .. } if html.contains("data-read=\"true\""))
    );
    let mut duplicate_read = message(&second, ClientKind::Event, "$notifications.read");
    duplicate_read.calls[0].params = vec![json!({"id": id})];
    assert_eq!(runtime.handle(duplicate_read, &viewer).await.unwrap(), read);
    let mut close = message(&second, ClientKind::Event, "$notifications.close");
    close.revision = 1;
    close.calls[0].params = vec![json!({"id": id})];
    let close = runtime.handle(close, &viewer).await.unwrap();
    assert!(matches!(&close.effects[0], Effect::Morph { html, .. } if !html.contains(&id)));
}

#[tokio::test]
async fn navigation_drops_old_toasts_but_new_page_keeps_receiving_notifications() {
    let runtime = LivecellRuntime::default();
    runtime.page("/a", || Subscribed).unwrap();
    runtime.page("/b", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let first = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    runtime
        .handle(message(&first, ClientKind::Event, "notify"), &viewer)
        .await
        .unwrap();
    let mut navigate = message(&first, ClientKind::Navigate, "/b");
    navigate.event_id = "navigate-with-toast".to_string();
    navigate.revision = 1;
    let navigated = runtime.handle(navigate, &viewer).await.unwrap();
    assert!(
        matches!(&navigated.effects[1], Effect::Morph { target, html } if target == "livecell-notifications" && !html.contains("data-notification-id"))
    );
    let connected = connect_attached(
        &runtime,
        ClientMessage {
            version: PROTOCOL_VERSION,
            connection: navigated.connection.clone().unwrap(),
            page: navigated.page.clone(),
            guard: None,
            csrf: navigated.csrf.clone().unwrap(),
            revision: navigated.revision,
            event_id: "connect-new-page".to_string(),
            kind: ClientKind::Connect,
            target: "connect".to_string(),
            payload: json!({}),
            updates: Vec::new(),
            calls: Vec::new(),
        },
        &viewer,
    )
    .await;
    assert!(connected.response.effects.is_empty());

    let notification = runtime
        .notify(&first.session, "success", "after navigation")
        .unwrap();
    let mut receiver = connected.receiver;
    loop {
        let push = receiver.recv().await.unwrap();
        if push.applies_to(&navigated.page) {
            assert!(
                matches!(push.effect(), Some(Effect::Morph { html, .. }) if html.contains(&notification.id))
            );
            break;
        }
    }
}

#[tokio::test]
async fn anonymous_viewer_cannot_mount_a_private_topic() {
    struct Private;
    impl LiveComponent for Private {
        fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
            context.subscribe("private:account");
            Box::pin(async { Ok(()) })
        }

        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::trusted("<div></div>")
        }
    }
    let runtime = LivecellRuntime::default();
    runtime.page("/private", || Private).unwrap();
    assert!(matches!(
        runtime.mount("/private", None, Viewer::anonymous()).await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
}

#[tokio::test]
async fn private_topics_use_the_configured_identity_authorizer() {
    struct Private;
    impl LiveComponent for Private {
        fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
            context.subscribe("private:account:7");
            Box::pin(async { Ok(()) })
        }

        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::trusted("<div></div>")
        }
    }
    let runtime = LivecellRuntime::default();
    runtime.topic_authorizer(crate::TopicAuthorizer::new(|viewer, topic| {
        viewer.subject() == Some("alice") && topic == "private:account:7"
    }));
    runtime.page("/private", || Private).unwrap();
    assert!(runtime
        .mount("/private", None, Viewer::authenticated("alice"))
        .await
        .is_ok());
    assert!(matches!(
        runtime
            .mount("/private", None, Viewer::authenticated("bob"))
            .await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
}

#[tokio::test]
async fn authenticated_viewers_can_use_private_topics_by_default() {
    struct Private;
    impl LiveComponent for Private {
        fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
            context.subscribe("private:account");
            Box::pin(async { Ok(()) })
        }

        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::trusted("<div></div>")
        }
    }
    let runtime = LivecellRuntime::default();
    runtime.page("/private", || Private).unwrap();
    assert!(runtime
        .mount("/private", None, Viewer::authenticated("alice"))
        .await
        .is_ok());
}

#[tokio::test]
async fn custom_notification_renderer_owns_the_server_html() {
    let runtime = LivecellRuntime::default();
    runtime.notification_renderer(crate::NotificationRenderer::new(|notifications| {
        Html::trusted(format!(
            "<aside data-livecell-id=\"livecell-notifications\">custom:{}</aside>",
            notifications[0].message
        ))
    }));
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let response = runtime
        .handle(message(&mounted, ClientKind::Event, "notify"), &viewer)
        .await
        .unwrap();
    assert!(
        matches!(&response.effects[1], Effect::Morph { html, .. } if html.contains("custom:updated"))
    );
}

#[tokio::test]
async fn explicit_drop_unsubscribes_while_disconnect_can_resume_until_ttl() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        resume_ttl: Duration::from_secs(60),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .connect(message(&mounted, ClientKind::Connect, "connect"), &viewer)
        .await
        .unwrap();
    let drop_message = message(&mounted, ClientKind::Drop, "drop");
    let dropped = runtime.handle(drop_message.clone(), &viewer).await.unwrap();
    assert_eq!(
        runtime.handle(drop_message, &viewer).await.unwrap(),
        dropped
    );
    assert_eq!(
        runtime
            .push(
                "public:counters",
                Effect::Event {
                    name: "counter:pushed".to_string(),
                    payload: json!({}),
                },
            )
            .await
            .unwrap(),
        0
    );
    assert!(matches!(
        runtime
            .connect(message(&mounted, ClientKind::Connect, "reconnect"), &viewer)
            .await,
        Err(RuntimeError::PageNotFound)
    ));
}

#[tokio::test]
async fn expired_session_drops_its_resumable_page() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        resume_ttl: Duration::from_nanos(1),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    assert!(matches!(
        runtime
            .connect(message(&mounted, ClientKind::Connect, "connect"), &viewer)
            .await,
        Err(RuntimeError::PageNotFound)
    ));
}

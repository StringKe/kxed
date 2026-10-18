use super::connection::connect_attached;
use super::session::{message, Subscribed};
use super::*;
use crate::NotificationRecord;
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
        .notify_local(&first.session, "info", "first only")
        .unwrap();
    let second = runtime
        .mount_in_session("/notifications", None, viewer.clone(), Some(&first.session))
        .await
        .unwrap();
    let shared = runtime
        .notify_local(&first.session, "success", "shared")
        .unwrap();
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
async fn each_page_renders_notifications_in_its_own_locale() {
    let runtime = LivecellRuntime::default();
    let (en, zh) = (crate::Locale::en(), crate::Locale::parse("zh-CN").unwrap());
    let catalog = crate::Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .build();
    runtime
        .i18n(catalog, en.clone(), vec![en.clone(), zh.clone()])
        .unwrap();
    runtime.page("/notifications", || Subscribed).unwrap();
    runtime.set_notification_renderer(crate::NotificationRenderer::new_localized(|_, language| {
        Html::text(&format!(
            "lang={} {}",
            language.locale().as_str(),
            crate::i18n::app_text(language, "greeting", &[])
        ))
    }));
    let viewer = Viewer::authenticated("alice");
    let english = runtime
        .mount_localized("/notifications", None, viewer.clone(), None, en)
        .await
        .unwrap();
    let chinese = runtime
        .mount_localized(
            "/notifications",
            None,
            viewer.clone(),
            Some(&english.session),
            zh,
        )
        .await
        .unwrap();
    for (mounted, event, greeting) in [
        (&english, "connect-en", "Hello"),
        (&chinese, "connect-zh", "你好"),
    ] {
        let expected = format!("lang={} {greeting}", mounted.locale.as_str());
        let mut connection = connect_attached(
            &runtime,
            message(mounted, ClientKind::Connect, event),
            &viewer,
        )
        .await;
        runtime
            .notify_local(&mounted.session, "info", "saved")
            .unwrap();
        let rendered = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            loop {
                let push = connection.receiver.recv().await.unwrap();
                if !push.applies_to(&mounted.page) {
                    continue;
                }
                if let Some(Effect::Morph { html, .. }) = push.effect() {
                    break html.clone();
                }
            }
        })
        .await
        .expect("the page receives its notification push");
        assert!(rendered.contains(&expected), "{rendered}");
    }
}

#[tokio::test]
async fn a_panicking_notification_renderer_fails_one_call_without_poisoning_the_runtime() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    runtime.set_notification_renderer(crate::NotificationRenderer::new(|notifications| {
        assert!(notifications.iter().all(|item| item.message != "boom"));
        Html::text("notifications")
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();

    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        runtime.notify_local(&mounted.session, "info", "boom")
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
        .notify_local(&mounted.session, "info", "fine")
        .expect("the session keeps accepting notifications");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_notification_renderer_does_not_block_other_sessions() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let gate = std::sync::Mutex::new((entered_tx, release_rx));
    runtime.set_notification_renderer(crate::NotificationRenderer::new(move |notifications| {
        if notifications.iter().any(|item| item.message == "slow") {
            let gate = gate.lock().unwrap();
            gate.0.send(()).unwrap();
            gate.1.recv().unwrap();
        }
        Html::text("notifications")
    }));
    let (alice, bob) = (Viewer::authenticated("alice"), Viewer::authenticated("bob"));
    let slow = runtime
        .mount("/notifications", None, alice.clone())
        .await
        .unwrap();
    let other = runtime
        .mount("/notifications", None, bob.clone())
        .await
        .unwrap();
    let mut connected = connect_attached(
        &runtime,
        message(&slow, ClientKind::Connect, "connect-slow"),
        &alice,
    )
    .await;
    let notifying = {
        let (runtime, session) = (runtime.clone(), slow.session.clone());
        tokio::task::spawn_blocking(move || runtime.notify_local(&session, "info", "slow"))
    };
    tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
        .await
        .unwrap();

    let other_notify = {
        let (runtime, session) = (runtime.clone(), other.session.clone());
        tokio::task::spawn_blocking(move || runtime.notify_local(&session, "info", "fast"))
    };
    let other_connect = {
        let (runtime, connect) = (
            runtime.clone(),
            message(&other, ClientKind::Connect, "connect-other"),
        );
        tokio::spawn(async move { connect_attached(&runtime, connect, &bob).await.page })
    };
    let unblocked = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        (other_notify.await, other_connect.await)
    })
    .await;
    release_tx.send(()).unwrap();
    let (notified, attached) =
        unblocked.expect("another session's renderer holds no process-wide lock");
    notified.unwrap().unwrap();
    assert_eq!(attached.unwrap(), other.page);

    notifying.await.unwrap().unwrap();
    let push = connected.receiver.recv().await.unwrap();
    assert!(push.applies_to(&slow.page));
}

#[tokio::test]
async fn synchronous_notify_and_broadcast_skip_an_expired_page() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_millis(5),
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
    runtime
        .notify_local(&mounted.session, "info", "expired")
        .unwrap();
    assert!(matches!(
        connected.receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

/// 宿主的会话转交只认它不持有的 token：本进程的会话照常写进本地通知槽，其余交给转交结果。
struct ForeignSessions {
    local: String,
}

impl crate::SessionRelay for ForeignSessions {
    fn notify(
        &self,
        session: &str,
        _level: &str,
        message: &str,
    ) -> Option<crate::SessionFuture<NotificationRecord>> {
        if session == self.local {
            return None;
        }
        let record = NotificationRecord {
            id: "relayed".to_string(),
            level: "info".to_string(),
            message: message.to_string(),
            read: false,
        };
        Some(Box::pin(async move { Ok(record) }))
    }

    fn notification_action(
        &self,
        session: &str,
        _page: &str,
        _id: &str,
        _close: bool,
    ) -> Option<crate::SessionFuture<Effect>> {
        (session != self.local).then(|| {
            Box::pin(async { Err(RuntimeError::SessionNotFound) }) as crate::SessionFuture<Effect>
        })
    }
}

#[tokio::test]
async fn notify_goes_through_the_installed_session_relay_only_for_sessions_held_elsewhere() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    runtime.set_cluster_relay(
        crate::ClusterRelay::new(|_| {}).with_sessions(ForeignSessions {
            local: mounted.session.clone(),
        }),
    );

    let local = runtime
        .notify(&mounted.session, "info", "here")
        .await
        .unwrap();
    assert_ne!(local.id, "relayed");
    let effect = runtime
        .notification_action(&mounted.session, &mounted.page, &local.id, false)
        .await
        .unwrap();
    assert!(matches!(effect, Effect::Morph { .. }), "{effect:?}");

    let foreign = "f".repeat(32);
    let relayed = runtime.notify(&foreign, "info", "there").await.unwrap();
    assert_eq!(
        (relayed.id.as_str(), relayed.message.as_str()),
        ("relayed", "there")
    );
    let missing = runtime
        .notification_action(&foreign, &mounted.page, "relayed", true)
        .await;
    assert!(
        matches!(missing, Err(RuntimeError::SessionNotFound)),
        "{missing:?}"
    );
}

use super::connection::connect_attached;
use super::session::{Subscribed, message};
use super::*;
use crate::NotificationRenderer;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicBool, Ordering};

fn contains(effects: &[Effect], text: &str) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::Morph { target, html } if target == "livecell-notifications" && html.contains(text))
    })
}

#[tokio::test]
async fn notification_renderers_can_reenter_the_same_lane_at_every_entry() {
    for entry in ["connect", "notify", "event", "navigate", "action"] {
        let runtime = LivecellRuntime::default();
        runtime.page("/notifications", || Subscribed).unwrap();
        runtime.page("/next", || Subscribed).unwrap();
        let viewer = Viewer::authenticated("alice");
        let mounted = runtime
            .mount("/notifications", None, viewer.clone())
            .await
            .unwrap();
        let seed = runtime
            .notify_session(&mounted.session, "info", "seed")
            .unwrap();
        let (lane, _) = runtime.inner.session_lane(&mounted.session).unwrap();
        let called = Arc::new(AtomicBool::new(false));
        runtime.set_notification_renderer(NotificationRenderer::new({
            let (runtime, session, called) =
                (runtime.clone(), mounted.session.clone(), called.clone());
            move |records, sink| {
                drop(
                    lane.try_lock()
                        .expect("renderer must not hold the notification lane"),
                );
                if !called.swap(true, Ordering::AcqRel) {
                    runtime.notify_session(&session, "info", "nested").unwrap();
                }
                NotificationRenderer::default().render_to(
                    records,
                    &runtime.language(crate::Locale::en()),
                    sink,
                )
            }
        }));
        let mut reconnect = message(&mounted, ClientKind::Connect, "verify");
        match entry {
            "connect" => {
                let mut connected = connect_attached(
                    &runtime,
                    message(&mounted, ClientKind::Connect, entry),
                    &viewer,
                )
                .await;
                assert!(!contains(&connected.response.effects, "nested"));
                let push = connected
                    .receiver
                    .try_recv()
                    .expect("nested notification must already be subscribed");
                assert!(
                    matches!(push.effect(), Some(Effect::Morph { html, .. }) if html.contains("nested"))
                );
            }
            "notify" => {
                runtime
                    .notify_session(&mounted.session, "info", "outer")
                    .unwrap();
            }
            "event" => {
                let response = runtime
                    .handle(message(&mounted, ClientKind::Event, "notify"), &viewer)
                    .await
                    .unwrap();
                reconnect.revision = response.revision;
            }
            "navigate" => {
                let response = runtime
                    .handle(message(&mounted, ClientKind::Navigate, "/next"), &viewer)
                    .await
                    .unwrap();
                reconnect.page = response.page;
                reconnect.connection = response.connection.unwrap();
                reconnect.csrf = response.csrf.unwrap();
                reconnect.revision = response.revision;
            }
            "action" => {
                runtime
                    .notification_action_local(&mounted.session, &mounted.page, &seed.id, false)
                    .unwrap();
            }
            _ => unreachable!(),
        };
        runtime.set_notification_renderer(NotificationRenderer::default());
        assert!(called.load(Ordering::Acquire), "{entry}");
        let connected = connect_attached(&runtime, reconnect, &viewer).await;
        assert!(contains(&connected.response.effects, "nested"), "{entry}");
        let html = connected
            .response
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Morph { target, html } if target == "livecell-notifications" => Some(html),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            html.matches("aria-label=\"nested\"").count(),
            1,
            "{entry}: {html}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_notification_commits_retry_stale_rendering_without_losing_messages() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    let mut connected = connect_attached(
        &runtime,
        message(&mounted, ClientKind::Connect, "connect"),
        &viewer,
    )
    .await;
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let gate = std::sync::Mutex::new(release_rx);
    let blocked = AtomicBool::new(false);
    runtime.set_notification_renderer(NotificationRenderer::new(move |records, sink| {
        if records.iter().any(|item| item.message == "slow")
            && !blocked.swap(true, Ordering::AcqRel)
        {
            entered_tx.send(()).unwrap();
            gate.lock().unwrap().recv_timeout(EVENT_LIMIT).unwrap();
        }
        sink.buf.push_escaped(
            &records
                .iter()
                .map(|item| item.message.as_str())
                .collect::<Vec<_>>()
                .join(","),
        );
    }));
    let slow = {
        let (runtime, session) = (runtime.clone(), mounted.session.clone());
        tokio::task::spawn_blocking(move || runtime.notify_session(&session, "info", "slow"))
    };
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(EVENT_LIMIT).unwrap())
        .await
        .unwrap();
    let fast = {
        let (runtime, session) = (runtime.clone(), mounted.session.clone());
        tokio::task::spawn_blocking(move || runtime.notify_session(&session, "info", "fast"))
    };
    let fast_result = tokio::time::timeout(EVENT_LIMIT, fast).await;
    release_tx.send(()).unwrap();
    fast_result
        .expect("same-lane writes must finish while a renderer is blocked")
        .unwrap()
        .unwrap();
    slow.await.unwrap().unwrap();
    let first = connected.receiver.try_recv().unwrap();
    let second = connected.receiver.try_recv().unwrap();
    assert!(
        matches!(first.effect(), Some(Effect::Morph { html, .. }) if html.contains("fast") && !html.contains("slow"))
    );
    assert!(
        matches!(second.effect(), Some(Effect::Morph { html, .. }) if html.contains("fast,slow"))
    );
    assert!(connected.receiver.try_recv().is_err());
    let reconnect = connect_attached(
        &runtime,
        message(&mounted, ClientKind::Connect, "reconnect"),
        &viewer,
    )
    .await;
    assert!(contains(&reconnect.response.effects, "fast,slow"));
}

#[tokio::test]
async fn notification_renderer_panics_are_isolated_to_one_page_in_a_session() {
    let runtime = LivecellRuntime::default();
    let (en, zh) = (crate::Locale::en(), crate::Locale::parse("zh-CN").unwrap());
    let catalog = crate::Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .build();
    runtime.i18n(catalog, en.clone(), vec![en, zh]).unwrap();
    runtime.page("/notifications", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let healthy = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    let broken = runtime
        .mount_localized(
            "/notifications",
            None,
            viewer.clone(),
            Some(&healthy.session),
            crate::Locale::parse("zh-CN").unwrap(),
        )
        .await
        .unwrap();
    let mut connected = connect_attached(
        &runtime,
        message(&healthy, ClientKind::Connect, "healthy"),
        &viewer,
    )
    .await;
    runtime.set_notification_renderer(NotificationRenderer::new_localized(
        |records, language, sink| {
            assert_ne!(
                language.locale().as_str(),
                "zh-CN",
                "this page renderer panics"
            );
            NotificationRenderer::default().render_to(records, language, sink)
        },
    ));
    let first = runtime
        .notify_session(&healthy.session, "info", "first")
        .unwrap();
    let push = connected.receiver.try_recv().unwrap();
    assert!(matches!(push.effect(), Some(Effect::Morph { html, .. }) if html.contains(&first.id)));
    assert!(matches!(
        runtime
            .connect(message(&broken, ClientKind::Connect, "broken"), &viewer)
            .await,
        Err(RuntimeError::Component(_))
    ));
    runtime
        .notification_action_local(&healthy.session, &healthy.page, &first.id, false)
        .unwrap();
    let second = runtime
        .notify_session(&healthy.session, "info", "second")
        .unwrap();
    let push = connected.receiver.try_recv().unwrap();
    assert!(
        matches!(push.effect(), Some(Effect::Morph { html, .. }) if html.contains(&first.id) && html.contains(&second.id) && html.contains("data-read=\"true\""))
    );
    runtime.set_notification_renderer(NotificationRenderer::default());
    let recovered = connect_attached(
        &runtime,
        message(&broken, ClientKind::Connect, "recovered"),
        &viewer,
    )
    .await;
    assert!(contains(&recovered.response.effects, &first.id));
    assert!(contains(&recovered.response.effects, &second.id));
}

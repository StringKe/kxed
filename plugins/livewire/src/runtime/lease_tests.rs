use super::session_tests::{message, Subscribed};
use super::*;
use std::time::{Duration, Instant};

#[tokio::test]
async fn websocket_navigation_moves_the_connection_lease_to_the_new_page() {
    let runtime = LivewireRuntime::try_new(LivewireLimits {
        resume_ttl: Duration::from_secs(1),
        ..LivewireLimits::default()
    })
    .unwrap();
    runtime.page("/a", || Subscribed).unwrap();
    runtime.page("/b", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    runtime
        .connect(message(&mounted, ClientKind::Connect, "connect"), &viewer)
        .await
        .unwrap();
    let navigation = message(&mounted, ClientKind::Navigate, "/b");
    let navigated = runtime.handle(navigation.clone(), &viewer).await.unwrap();

    runtime
        .transfer_connection(&mounted.session, &mounted.page, &navigated.page)
        .unwrap();
    // 用块作用域而不是显式 drop：确保 guard 的 storage 在离开块时就结束，
    // 不给 clippy 的 await_holding_lock 分析留下跨越后续 await 的机会。
    {
        let sessions = runtime.inner.sessions.lock().unwrap();
        let session = sessions.get(&mounted.session).unwrap();
        assert!(!session.pages.contains_key(&mounted.page));
        assert_eq!(
            session
                .pages
                .get(&navigated.page)
                .unwrap()
                .active_connections,
            1
        );
    }

    let stale = Instant::now() - Duration::from_millis(500);
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&mounted.session)
        .unwrap()
        .pages
        .get_mut(&navigated.page)
        .unwrap()
        .last_seen = stale;
    assert_eq!(
        runtime.handle(navigation.clone(), &viewer).await.unwrap(),
        navigated
    );
    assert!(
        runtime
            .inner
            .sessions
            .lock()
            .unwrap()
            .get(&mounted.session)
            .unwrap()
            .pages
            .get(&navigated.page)
            .unwrap()
            .last_seen
            > stale
    );

    runtime.disconnect(&mounted.session, &navigated.page);
    assert_eq!(
        runtime
            .inner
            .sessions
            .lock()
            .unwrap()
            .get(&mounted.session)
            .unwrap()
            .pages
            .get(&navigated.page)
            .unwrap()
            .active_connections,
        0
    );
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&mounted.session)
        .unwrap()
        .pages
        .get_mut(&navigated.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_secs(2);
    assert_eq!(
        runtime.handle(navigation, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
}

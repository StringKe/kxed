use super::session::{message, Subscribed};
use super::*;
use std::time::{Duration, Instant};

#[tokio::test]
async fn websocket_navigation_moves_the_connection_lease_to_the_new_page() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_secs(1),
        ..LivecellLimits::default()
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

#[tokio::test]
async fn stale_connections_only_survive_through_their_connection_freshness() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_secs(1),
        connection_idle_timeout: Duration::from_millis(50),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/a", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    runtime
        .connect(message(&mounted, ClientKind::Connect, "connect"), &viewer)
        .await
        .unwrap();

    // last_seen 过期但连接新鲜：活跃连接继续保活。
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
        .last_seen = Instant::now() - Duration::from_secs(2);
    assert_eq!(runtime.sweep_expired().await, 0);

    // keepalive 停止后 page 已到死线：宿主的一次 touch_connection 即可复活。
    let stale = Instant::now() - Duration::from_secs(10);
    {
        let mut sessions = runtime.inner.sessions.lock().unwrap();
        let lease = sessions
            .get_mut(&mounted.session)
            .unwrap()
            .pages
            .get_mut(&mounted.page)
            .unwrap();
        lease.connection_seen = stale;
        lease.last_seen = stale;
    }
    runtime
        .touch_connection(&mounted.session, &mounted.page)
        .unwrap();
    assert_eq!(runtime.sweep_expired().await, 0);

    // 没有后续 keepalive 也没有命令流量：connection_idle_timeout 到期后不再被活跃连接保活。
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
        .connection_seen = Instant::now() - Duration::from_millis(60);
    assert_eq!(runtime.sweep_expired().await, 1);
    assert!(!runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .contains_key(&mounted.page));
}

#[tokio::test]
async fn touch_connection_requires_a_live_session_and_page() {
    let runtime = LivecellRuntime::default();
    runtime.page("/a", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    assert_eq!(
        runtime.touch_connection("ghost", &mounted.page),
        Err(RuntimeError::SessionNotFound)
    );
    assert_eq!(
        runtime.touch_connection(&mounted.session, "ghost"),
        Err(RuntimeError::PageNotFound)
    );
    runtime
        .touch_connection(&mounted.session, &mounted.page)
        .unwrap();
}

fn age_lease(runtime: &LivecellRuntime, session: &str, page: &str) {
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(session)
        .unwrap()
        .pages
        .get_mut(page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_secs(2);
}

#[tokio::test]
async fn http_only_pages_with_page_credentials_keep_the_full_resume_window() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        unconnected_idle_timeout: Duration::from_secs(1),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/a", || Subscribed).unwrap();
    runtime.page("/b", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let forged = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let mut wrong = message(&forged, ClientKind::Event, "save");
    wrong.csrf = "forged".to_string();
    assert_eq!(
        runtime.handle(wrong, &viewer).await,
        Err(RuntimeError::Unauthorized)
    );
    let polled = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    runtime
        .handle(message(&polled, ClientKind::Event, "save"), &viewer)
        .await
        .unwrap();
    let moved = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let navigated = runtime
        .handle(message(&moved, ClientKind::Navigate, "/b"), &viewer)
        .await
        .unwrap();
    age_lease(&runtime, &forged.session, &forged.page);
    age_lease(&runtime, &polled.session, &polled.page);
    age_lease(&runtime, &moved.session, &navigated.page);

    // 没有 WS 的页面靠带凭据的 HTTP 命令认领；凭据不符的命令不算认领。
    assert_eq!(runtime.sweep_expired().await, 1);
    let pages = runtime.inner.pages.lock().unwrap();
    assert!(!pages.contains_key(&forged.page));
    assert!(pages.contains_key(&polled.page));
    assert!(pages.contains_key(&navigated.page));
}

#[tokio::test]
async fn commands_leave_unrelated_stale_pages_to_the_periodic_sweep() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_secs(1),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/a", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let idle = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let active = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&idle.session)
        .unwrap()
        .pages
        .get_mut(&idle.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_secs(2);

    runtime
        .connect(message(&active, ClientKind::Connect, "connect"), &viewer)
        .await
        .unwrap();
    assert!(runtime.inner.pages.lock().unwrap().contains_key(&idle.page));
    assert_eq!(runtime.sweep_expired().await, 1);
}

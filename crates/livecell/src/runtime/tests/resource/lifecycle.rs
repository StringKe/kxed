use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn session_capacity_reclaims_only_the_disconnected_page(
        capacity in 1usize..7,
        disconnects in prop::collection::vec(0usize..18, 1..10),
    ) {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let runtime = LivecellRuntime::with_limits(LivecellLimits {
                max_pages_per_session: capacity,
                ..LivecellLimits::default()
            }).unwrap();
            runtime.page("/p", || SizedPage {
                body: "small".to_owned(),
                dropped: Arc::new(AtomicUsize::new(0)),
            }).unwrap();
            let viewer = Viewer::anonymous();
            let attach = async |mounted: MountedPage| {
                let mut connect = message(&mounted, "connect", 0, "open");
                connect.kind = ClientKind::Connect;
                connect.calls.clear();
                super::super::connection::connect_attached(&runtime, connect, &viewer).await
            };
            let first = runtime.mount("/p", None, viewer.clone()).await.unwrap();
            let session = first.session.clone();
            let mount = || runtime.mount_in_session("/p", None, viewer.clone(), Some(&session));
            let mut active = vec![attach(first).await];
            while active.len() < capacity {
                active.push(attach(mount().await.unwrap()).await);
            }
            for choice in disconnects {
                assert!(matches!(mount().await, Err(MountError::ResourceLimit {
                    resource: "recoverable pages per session", limit
                }) if limit == capacity));
                let index = choice % capacity;
                let old = active[index].page.clone();
                runtime.disconnect(&session, &old);
                let replacement = mount().await.expect("断开一页后应能复用容量");
                assert_eq!(replacement.session, session);
                active[index] = attach(replacement).await;
                assert!(matches!(runtime.touch_connection(&session, &old), Err(RuntimeError::PageNotFound)));
                for socket in &active {
                    runtime.touch_connection(&session, &socket.page).unwrap();
                }
            }
        });
    }
}

#[tokio::test]
async fn mount_limits_html_assets_and_recoverable_pages_without_leaking_components() {
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages_per_session: 1,
        max_html_bytes: 256,
        max_assets_per_response: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    let probe = drops.clone();
    runtime
        .page("/small", move || SizedPage {
            body: "small".to_string(),
            dropped: probe.clone(),
        })
        .unwrap();
    runtime
        .page("/large", || SizedPage {
            body: "x".repeat(1024),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    runtime.page("/assets", || AssetHeavy).unwrap();
    let viewer = Viewer::anonymous();
    let first = runtime.mount("/small", None, viewer.clone()).await.unwrap();
    // 未连接的旧页达到每会话上限时优先淘汰，新页保留原 session 成功挂载。
    let second = runtime
        .mount_in_session("/small", None, viewer.clone(), Some(&first.session))
        .await
        .unwrap();
    assert_eq!(second.session, first.session);
    runtime.sweep_expired().await;
    assert_eq!(drops.load(Ordering::Acquire), 1);

    // 当唯一槽位已有活跃连接时，不可淘汰，再次挂载才触发 per-session 上限且不泄漏被拒组件。
    let mut connect = message(&second, "unused", 0, "connect-active");
    connect.kind = ClientKind::Connect;
    connect.calls.clear();
    let _attached = runtime.connect(connect, &viewer).await.unwrap();
    assert!(matches!(
        runtime
            .mount_in_session("/small", None, viewer.clone(), Some(&second.session))
            .await,
        Err(MountError::ResourceLimit {
            resource: "recoverable pages per session",
            limit: 1
        })
    ));
    assert_eq!(drops.load(Ordering::Acquire), 2);
    assert!(matches!(
        runtime.mount("/large", None, viewer.clone()).await,
        Err(MountError::ResourceLimit {
            resource: "html bytes",
            ..
        })
    ));
    assert!(matches!(
        runtime.mount("/assets", None, viewer).await,
        Err(MountError::ResourceLimit {
            resource: "assets per response",
            ..
        })
    ));
}

#[tokio::test]
async fn session_eviction_prefers_unconnected_and_idle_pages_over_active_connections() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages_per_session: 2,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/p", || SizedPage {
            body: "small".to_string(),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let p1 = runtime.mount("/p", None, viewer.clone()).await.unwrap();
    let session = p1.session.clone();
    let mut c1 = message(&p1, "unused", 0, "c1");
    c1.kind = ClientKind::Connect;
    c1.calls.clear();
    let _attached1 = runtime.connect(c1, &viewer).await.unwrap();

    // 第二页未连接；再挂第三页时应淘汰未连接的 p2，保住活跃连接中的 p1。
    let p2 = runtime
        .mount_in_session("/p", None, viewer.clone(), Some(&session))
        .await
        .unwrap();
    let p3 = runtime
        .mount_in_session("/p", None, viewer.clone(), Some(&session))
        .await
        .unwrap();
    assert_eq!(p3.session, session);
    assert!(runtime.inner.pages.read().unwrap().contains_key(&p1.page));
    assert!(!runtime.inner.pages.read().unwrap().contains_key(&p2.page));
    assert!(runtime.inner.pages.read().unwrap().contains_key(&p3.page));

    // p3 也建立活跃连接后，两个槽位均活跃，第四页必须拒绝。
    let mut c3 = message(&p3, "unused", 0, "c3");
    c3.kind = ClientKind::Connect;
    c3.calls.clear();
    let _attached3 = runtime.connect(c3, &viewer).await.unwrap();
    assert!(matches!(
        runtime
            .mount_in_session("/p", None, viewer.clone(), Some(&session))
            .await,
        Err(MountError::ResourceLimit {
            resource: "recoverable pages per session",
            limit: 2
        })
    ));

    // 断开 p1 后变为已认领空闲，再次挂载应淘汰空闲的 p1 并保住活跃的 p3。
    runtime.disconnect(&session, &p1.page);
    let p4 = runtime
        .mount_in_session("/p", None, viewer, Some(&session))
        .await
        .unwrap();
    assert_eq!(p4.session, session);
    assert!(!runtime.inner.pages.read().unwrap().contains_key(&p1.page));
    assert!(runtime.inner.pages.read().unwrap().contains_key(&p3.page));
    assert!(runtime.inner.pages.read().unwrap().contains_key(&p4.page));
}

#[tokio::test]
async fn oversized_event_navigation_keeps_the_old_page_and_does_not_commit_a_new_page() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_response_bytes: 8 * 1024,
        max_html_bytes: 4 * 1024,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/small", || SizedPage {
            body: "small".to_string(),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    runtime
        .page("/large", || SizedPage {
            body: "x".repeat(3 * 1024),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    runtime
        .page("/too-large", || SizedPage {
            body: "x".repeat(5 * 1024),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/small", None, viewer.clone()).await.unwrap();
    let response = runtime
        .handle(message(&mounted, "navigate", 0, "navigate-1"), &viewer)
        .await
        .unwrap();
    assert_eq!(response.page, mounted.page);
    assert_eq!(response.revision, 1);
    assert_eq!(response.error.as_ref().unwrap().code, "resource_limit");
    assert_eq!(runtime.inner.pages.read().unwrap().len(), 1);
    let (lane, _) = runtime.inner.session_lane(&mounted.session).unwrap();
    assert!(lane.lock().unwrap().is_empty());
    let mut explicit = message(&mounted, "unused", 1, "navigate-explicit");
    explicit.kind = ClientKind::Navigate;
    explicit.target = "/too-large".to_string();
    explicit.calls.clear();
    assert!(matches!(
        runtime.handle(explicit, &viewer).await,
        Err(RuntimeError::Navigation(MountError::ResourceLimit {
            resource: "html bytes",
            ..
        }))
    ));
    assert_eq!(runtime.inner.pages.read().unwrap().len(), 1);
    runtime
        .handle(message(&mounted, "shrink", 1, "after-navigation"), &viewer)
        .await
        .unwrap();
}

#[tokio::test]
async fn stats_report_live_pages_and_count_global_capacity_rejections() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/a", || SizedPage {
            body: "small".to_string(),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    assert_eq!(
        runtime.metrics_snapshot(),
        LivecellMetricsSnapshot::default()
    );
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    assert_eq!(
        runtime.mount("/a", None, viewer).await.err(),
        Some(MountError::Capacity)
    );
    let stats = runtime.metrics_snapshot();
    assert_eq!((stats.pages, stats.sessions), (1, 1));
    assert_eq!(stats.mount_capacity_reject_total, 1);

    runtime.drop_page(&mounted.page).await.unwrap();
    assert_eq!(runtime.metrics_snapshot().pages, 0);
    assert_eq!(runtime.metrics_snapshot().mount_capacity_reject_total, 1);
}

#[tokio::test]
async fn navigation_can_replace_the_page_at_global_and_session_capacity() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages: 1,
        max_pages_per_session: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    for path in ["/a", "/b"] {
        runtime
            .page(path, || SizedPage {
                body: "small".to_string(),
                dropped: Arc::new(AtomicUsize::new(0)),
            })
            .unwrap();
    }
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let mut navigate = message(&mounted, "unused", 0, "replace-at-capacity");
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/b".to_string();
    navigate.calls.clear();
    let response = runtime.handle(navigate, &viewer).await.unwrap();
    assert_ne!(response.page, mounted.page);
    assert_eq!(runtime.inner.pages.read().unwrap().len(), 1);
    assert_eq!(
        runtime
            .inner
            .sessions
            .read()
            .unwrap()
            .get(&mounted.session)
            .unwrap()
            .pages
            .len(),
        1
    );
}

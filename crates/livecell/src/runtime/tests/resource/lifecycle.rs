use super::*;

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
    assert!(matches!(
        runtime
            .mount_in_session("/small", None, viewer.clone(), Some(&first.session))
            .await,
        Err(MountError::ResourceLimit {
            resource: "recoverable pages per session",
            limit: 1
        })
    ));
    assert_eq!(drops.load(Ordering::Acquire), 1);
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

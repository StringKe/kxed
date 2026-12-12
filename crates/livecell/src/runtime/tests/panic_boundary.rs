use super::*;
use crate::{ClientMessage, ComponentCall, QueryCtx, RenderSink, PROTOCOL_VERSION};
use serde_json::json;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 在 `stages` 列出的入口 panic。mount、authorize 在返回 future 之前同步 panic，其余在 future 里；
/// `rerender` 是同一实例的第二次渲染，重挂回放之后的渲染据此单独 panic。
struct Trap {
    stages: &'static [&'static str],
    renders: AtomicUsize,
    drops: Arc<AtomicUsize>,
}

impl Trap {
    fn trip(&self, stage: &str) {
        let tripped = self.stages.contains(&stage);
        assert!(!tripped, "component {stage} panicked");
    }
}

impl LiveComponent for Trap {
    fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> impl Future<Output = crate::LiveResult> + Send {
        self.trip("mount");
        async { Ok(()) }
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        self.trip("event");
        Ok(())
    }

    fn authorize_query(
        &mut self,
        _viewer: &Viewer,
    ) -> impl Future<Output = crate::LiveResult> + Send {
        self.trip("authorize");
        async { Ok(()) }
    }

    async fn query(&self, _event: ComponentEvent, _ctx: &mut QueryCtx<'_>) -> crate::LiveResult {
        self.trip("query");
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let first = self.renders.fetch_add(1, Ordering::SeqCst) == 0;
        self.trip(if first { "render" } else { "rerender" });
        sink.buf.push_static("trap");
    }

    async fn drop_component(&mut self) -> crate::LiveResult {
        self.drops.fetch_add(1, Ordering::SeqCst);
        self.trip("drop");
        Ok(())
    }
}

fn trap_runtime(stages: &'static [&'static str]) -> (LivecellRuntime, Arc<AtomicUsize>) {
    let runtime = LivecellRuntime::default();
    let drops = Arc::new(AtomicUsize::new(0));
    for (path, stages) in [("/trap", stages), ("/safe", &[][..])] {
        let drops = drops.clone();
        // 第 0 个实例是注册时收集 procedure 名字的探测渲染，不设陷阱。
        let built = AtomicUsize::new(0);
        runtime
            .page(path, move || Trap {
                stages: if built.fetch_add(1, Ordering::SeqCst) == 0 {
                    &[]
                } else {
                    stages
                },
                renders: AtomicUsize::new(0),
                drops: drops.clone(),
            })
            .unwrap();
    }
    (runtime, drops)
}

fn command(mounted: &MountedPage, kind: ClientKind, target: &str) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "panic-1".to_string(),
        kind,
        target: target.to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: match kind {
            ClientKind::Navigate => Vec::new(),
            _ => vec![ComponentCall {
                method: target.to_string(),
                params: Vec::new(),
                metadata: json!({}),
            }],
        },
        last_applied_seq: None,
    }
}

fn assert_nothing_left(runtime: &LivecellRuntime) {
    let stats = runtime.metrics_snapshot();
    assert_eq!((stats.pages, stats.sessions), (0, 0), "{stats:?}");
}

async fn mount_fails(stages: &'static [&'static str]) {
    let (runtime, drops) = trap_runtime(stages);
    let mounted = runtime.mount("/trap", None, Viewer::anonymous()).await;
    assert!(
        matches!(mounted, Err(MountError::Component(_))),
        "{:?}",
        mounted.err()
    );
    assert_nothing_left(&runtime);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_component_mount_panic_fails_the_mount_without_registering_a_page() {
    mount_fails(&["mount"]).await;
}

#[tokio::test]
async fn a_component_render_panic_during_mount_fails_the_mount_without_registering_a_page() {
    mount_fails(&["render"]).await;
}

/// 查询与授权都可能在 panic 前改过组件内部状态：page 摘除，同一 event_id 重发只得到 page 已回收。
async fn query_retires(stages: &'static [&'static str]) {
    let (runtime, _) = trap_runtime(stages);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/trap", None, viewer.clone()).await.unwrap();
    let query = command(&mounted, ClientKind::Query, "value");
    let first = runtime.handle(query.clone(), &viewer).await;
    assert!(
        matches!(first, Err(RuntimeError::Component(_))),
        "{first:?}"
    );
    assert_nothing_left(&runtime);
    assert_eq!(
        runtime.handle(query, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
}

#[tokio::test]
async fn a_component_query_panic_retires_the_page() {
    query_retires(&["query"]).await;
}

#[tokio::test]
async fn a_component_authorize_query_panic_retires_the_page() {
    query_retires(&["authorize"]).await;
}

#[tokio::test]
async fn a_navigation_target_panicking_in_mount_keeps_the_origin_page() {
    let (runtime, _) = trap_runtime(&["mount"]);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/safe", None, viewer.clone()).await.unwrap();
    let navigate = command(&mounted, ClientKind::Navigate, "/trap");
    let outcome = runtime.handle(navigate, &viewer).await;
    assert!(
        matches!(
            outcome,
            Err(RuntimeError::Navigation(MountError::Component(_)))
        ),
        "{outcome:?}"
    );
    assert_eq!(runtime.metrics_snapshot().pages, 1);
    let mut probe = command(&mounted, ClientKind::Query, "value");
    probe.event_id = "probe".to_string();
    assert!(runtime.handle(probe, &viewer).await.is_ok());
}

#[tokio::test]
async fn a_drop_panic_after_an_event_panic_still_cleans_the_session() {
    let (runtime, drops) = trap_runtime(&["event", "drop"]);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/trap", None, viewer.clone()).await.unwrap();
    let outcome = runtime
        .handle(command(&mounted, ClientKind::Event, "save"), &viewer)
        .await;
    assert!(
        matches!(outcome, Err(RuntimeError::Component(_))),
        "{outcome:?}"
    );
    assert_nothing_left(&runtime);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_drop_panic_reports_a_component_error_and_still_cleans_the_session() {
    let (runtime, drops) = trap_runtime(&["drop"]);
    let mounted = runtime
        .mount("/trap", None, Viewer::anonymous())
        .await
        .unwrap();
    let dropped = runtime.drop_page(&mounted.page).await;
    assert!(
        matches!(dropped, Err(RuntimeError::Component(_))),
        "{dropped:?}"
    );
    assert_nothing_left(&runtime);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_component_render_panic_during_remount_replay_drops_the_new_page() {
    let (runtime, drops) = trap_runtime(&["rerender"]);
    runtime.set_recovery_enabled(true);
    let viewer = Viewer::anonymous();
    let remount = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: "stale-connection".to_string(),
        page: "dead-page-token".to_string(),
        guard: None,
        csrf: "stale-csrf".to_string(),
        revision: 0,
        event_id: "r1".to_string(),
        kind: ClientKind::Remount,
        target: "/trap".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    };
    let outcome = runtime.remount(remount, &viewer, None).await;
    assert!(
        matches!(outcome, Err(RuntimeError::Component(_))),
        "{outcome:?}"
    );
    assert_nothing_left(&runtime);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

use super::support::message;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct MountProbe {
    mounts: Arc<AtomicUsize>,
}

impl LiveComponent for MountProbe {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> crate::ComponentFuture<'a> {
        self.mounts.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("probe")
    }
}
/// 只放行前缀匹配的路径，其余一律 Deny：宿主的 path rule 在 engine 侧的最小复刻。
struct PrefixAuthorizer {
    allowed: &'static str,
    seen: Arc<Mutex<Vec<(String, AuthorizeReason)>>>,
}

impl NavigationAuthorizer for PrefixAuthorizer {
    fn authorize<'a>(
        &'a self,
        request: NavigationAuthorizeRequest<'a>,
    ) -> NavigationDecisionFuture<'a> {
        let decision = if request.path.starts_with(self.allowed) {
            NavigationDecision::Allow
        } else {
            NavigationDecision::Deny
        };
        self.seen
            .lock()
            .unwrap()
            .push((request.path.to_string(), request.reason));
        Box::pin(async move { decision })
    }
}

#[tokio::test]
async fn an_injected_authorizer_denies_navigate_and_remount_targets() {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    let mounts = Arc::new(AtomicUsize::new(0));
    let probe = mounts.clone();
    runtime
        .page("/public", move || MountProbe {
            mounts: probe.clone(),
        })
        .unwrap();
    let probe = mounts.clone();
    runtime
        .page("/admin", move || MountProbe {
            mounts: probe.clone(),
        })
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    runtime.navigation_authorizer(Arc::new(PrefixAuthorizer {
        allowed: "/public",
        seen: seen.clone(),
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/public", None, viewer.clone())
        .await
        .unwrap();
    let mounts_after_initial = mounts.load(Ordering::Acquire);

    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/admin".to_string();
    navigate.calls.clear();
    assert_eq!(
        runtime.handle(navigate, &viewer).await.unwrap_err(),
        RuntimeError::Forbidden
    );

    let mut remount = message(&mounted);
    remount.kind = ClientKind::Remount;
    remount.target = "/admin".to_string();
    remount.calls.clear();
    assert_eq!(
        runtime.remount(remount, &viewer, None).await.unwrap_err(),
        RuntimeError::Forbidden
    );
    // 被拒的目标既不 mount 组件也不建 page，旧 page 原样保留。
    assert_eq!(mounts.load(Ordering::Acquire), mounts_after_initial);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("/admin".to_string(), AuthorizeReason::Navigate),
            ("/admin".to_string(), AuthorizeReason::Remount),
        ]
    );

    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/public?tab=1".to_string();
    navigate.calls.clear();
    let response = runtime.handle(navigate, &viewer).await.unwrap();
    assert_ne!(response.page, mounted.page);
}

struct FailingBackend;

impl NavigationAuthorizer for FailingBackend {
    fn authorize<'a>(
        &'a self,
        _request: NavigationAuthorizeRequest<'a>,
    ) -> NavigationDecisionFuture<'a> {
        Box::pin(async { NavigationDecision::Unavailable })
    }
}

#[tokio::test]
async fn an_unavailable_authorization_backend_is_a_retryable_busy_not_a_denial() {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    let mounts = Arc::new(AtomicUsize::new(0));
    let probe = mounts.clone();
    runtime
        .page("/public", move || MountProbe {
            mounts: probe.clone(),
        })
        .unwrap();
    runtime.navigation_authorizer(Arc::new(FailingBackend));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/public", None, viewer.clone())
        .await
        .unwrap();

    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/public".to_string();
    navigate.calls.clear();
    let busy = RuntimeError::Busy {
        resource: "navigation authorization",
    };
    assert_eq!(runtime.handle(navigate, &viewer).await.unwrap_err(), busy);
    let mut remount = message(&mounted);
    remount.kind = ClientKind::Remount;
    remount.target = "/public".to_string();
    remount.calls.clear();
    assert_eq!(
        runtime.remount(remount, &viewer, None).await.unwrap_err(),
        busy
    );
    assert_eq!(runtime.stats().navigation_unavailable, 2);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn navigation_without_an_authorizer_keeps_every_registered_path_reachable() {
    let runtime = LivecellRuntime::default();
    let mounts = Arc::new(AtomicUsize::new(0));
    let probe = mounts.clone();
    runtime
        .page("/public", move || MountProbe {
            mounts: probe.clone(),
        })
        .unwrap();
    let probe = mounts.clone();
    runtime
        .page("/admin", move || MountProbe {
            mounts: probe.clone(),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/public", None, viewer.clone())
        .await
        .unwrap();
    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/admin".to_string();
    navigate.calls.clear();
    let response = runtime.handle(navigate, &viewer).await.unwrap();
    assert_ne!(response.page, mounted.page);
    assert_eq!(mounts.load(Ordering::Acquire), 2);
}

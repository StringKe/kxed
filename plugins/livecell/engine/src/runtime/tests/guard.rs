use super::support::message;
use super::*;
use crate::{ComponentCall, ComponentFuture};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 路径前缀决定页面 guard，viewer 的 guard 不同就要求整页加载：宿主 RouteAuthorizer 的最小复刻。
struct GuardAuthorizer;

impl NavigationAuthorizer for GuardAuthorizer {
    fn authorize<'a>(
        &'a self,
        request: NavigationAuthorizeRequest<'a>,
    ) -> NavigationDecisionFuture<'a> {
        let guard = if request.path.starts_with("/admin") {
            "admin"
        } else {
            "user"
        };
        let decision = if request.viewer.guard() == Some(guard) {
            NavigationDecision::Allow
        } else {
            NavigationDecision::Reload
        };
        Box::pin(async move { decision })
    }
}

struct GuardPage(Arc<AtomicUsize>);

impl LiveComponent for GuardPage {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if let Some(url) = event.payload["url"].as_str().filter(|url| !url.is_empty()) {
                context.navigate(url);
            }
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("guarded")
    }
}

fn runtime() -> (LivecellRuntime, Arc<AtomicUsize>) {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    let mounts = Arc::new(AtomicUsize::new(0));
    for path in ["/user", "/user/other", "/admin"] {
        let mounts = mounts.clone();
        runtime
            .page(path, move || GuardPage(mounts.clone()))
            .unwrap();
    }
    runtime.navigation_authorizer(Arc::new(GuardAuthorizer));
    (runtime, mounts)
}

fn navigate(mounted: &MountedPage, event_id: &str, target: &str) -> ClientMessage {
    let mut navigate = message(mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.event_id = event_id.to_string();
    navigate.target = target.to_string();
    navigate.calls.clear();
    navigate
}

fn go(mounted: &MountedPage, revision: u64, url: &str) -> ClientMessage {
    let mut event = message(mounted);
    event.event_id = format!("go-{revision}");
    event.revision = revision;
    event.calls = vec![ComponentCall {
        method: "go".to_string(),
        params: vec![json!({ "url": url })],
        metadata: json!({}),
    }];
    event
}

#[tokio::test]
async fn only_the_same_guard_and_subject_operate_a_page() {
    let (runtime, _) = runtime();
    let user = Viewer::authenticated("7").with_guard("user");
    let mounted = runtime.mount("/user", None, user.clone()).await.unwrap();
    assert_eq!(mounted.guard.as_deref(), Some("user"));
    for stranger in [
        Viewer::authenticated("7").with_guard("admin"),
        Viewer::authenticated("7"),
        Viewer::anonymous().with_guard("user"),
    ] {
        assert_eq!(
            runtime.handle(go(&mounted, 0, ""), &stranger).await,
            Err(RuntimeError::Unauthorized),
            "{stranger:?}"
        );
    }
    assert_eq!(
        runtime
            .handle(go(&mounted, 0, ""), &user)
            .await
            .unwrap()
            .revision,
        1
    );

    // 未登录的 admin 页同样绑定 guard：同一浏览器里 user 的身份或无 guard 的匿名者都不能操作。
    let visitor = Viewer::anonymous().with_guard("admin");
    let anonymous = runtime
        .mount("/admin", None, visitor.clone())
        .await
        .unwrap();
    assert_eq!(anonymous.guard.as_deref(), Some("admin"));
    for stranger in [Viewer::anonymous(), user.clone()] {
        assert_eq!(
            runtime.handle(go(&anonymous, 0, ""), &stranger).await,
            Err(RuntimeError::Unauthorized)
        );
    }
    assert!(runtime
        .handle(go(&anonymous, 0, ""), &visitor)
        .await
        .is_ok());
}

#[tokio::test]
async fn navigating_into_another_guard_reloads_and_keeps_the_current_page() {
    let (runtime, mounts) = runtime();
    let user = Viewer::authenticated("7").with_guard("user");
    let mounted = runtime.mount("/user", None, user.clone()).await.unwrap();

    let reload = runtime
        .handle(navigate(&mounted, "nav-1", "/admin?tab=1"), &user)
        .await
        .unwrap();
    assert_eq!(
        reload.effects,
        vec![Effect::Redirect {
            url: "/admin?tab=1".to_string()
        }]
    );
    assert_eq!(reload.page, mounted.page);
    assert_eq!(reload.revision, mounted.revision);
    assert_eq!(reload.event_id.as_deref(), Some("nav-1"));
    assert_eq!((reload.connection, reload.csrf), (None, None));
    assert_eq!(mounts.load(Ordering::Acquire), 1);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
    // 整页加载可能失败，重发同一条 navigate 仍得到同样的 Redirect，旧 page 继续可用。
    let again = runtime
        .handle(navigate(&mounted, "nav-1", "/admin?tab=1"), &user)
        .await
        .unwrap();
    assert_eq!(again.effects, reload.effects);
    assert_eq!(
        runtime
            .handle(go(&mounted, 0, ""), &user)
            .await
            .unwrap()
            .revision,
        1
    );

    let mut same = navigate(&mounted, "nav-2", "/user/other");
    same.revision = 1;
    let same = runtime.handle(same, &user).await.unwrap();
    assert_ne!(same.page, mounted.page);
    assert!(same
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Navigate { url } if url == "/user/other")));
    assert_eq!(mounts.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn an_event_that_navigates_into_another_guard_returns_a_redirect_effect() {
    let (runtime, mounts) = runtime();
    let user = Viewer::authenticated("7").with_guard("user");
    let mounted = runtime.mount("/user", None, user.clone()).await.unwrap();
    let response = runtime
        .handle(go(&mounted, 0, "/admin"), &user)
        .await
        .unwrap();
    assert_eq!(response.page, mounted.page);
    assert_eq!(response.revision, 1);
    assert_eq!(response.error, None);
    assert!(response
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Redirect { url } if url == "/admin")));
    assert!(!response
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Navigate { .. })));
    assert_eq!(mounts.load(Ordering::Acquire), 1);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn remount_into_another_guard_is_forbidden() {
    let (runtime, mounts) = runtime();
    let user = Viewer::authenticated("7").with_guard("user");
    let mounted = runtime.mount("/user", None, user.clone()).await.unwrap();
    let mut remount = navigate(&mounted, "remount-1", "/admin");
    remount.kind = ClientKind::Remount;
    assert_eq!(
        runtime.remount(remount, &user, None).await.unwrap_err(),
        RuntimeError::Forbidden
    );
    assert_eq!(mounts.load(Ordering::Acquire), 1);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
}

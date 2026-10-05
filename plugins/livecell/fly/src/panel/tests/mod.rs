mod concurrency;
mod navigation;
mod teardown;
mod theme;

use super::{Panel, PanelAccess, PanelFuture};
use crate::resource::tests::{call, message, support::Notes, update};
use crate::{ResourceAccess, ACTION_SAVE};
use kxed_livecell_sdui::{
    ClientKind, ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError,
    LiveErrorKind, LivecellRuntime, MountContext, MountError, QueryContext, RenderContext,
    RuntimeError, Viewer,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Access(AtomicBool);

impl PanelAccess for Access {
    fn allows<'a>(&'a self, _: &'a str, viewer: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        let allowed = self.0.load(Ordering::SeqCst) && viewer.subject() == Some("alice");
        Box::pin(async move { Ok(allowed) })
    }
}

struct Counter {
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl LiveComponent for Counter {
    fn mount<'a>(&'a mut self, _: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        _: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn query<'a>(
        &'a self,
        _: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        let value = self.calls.fetch_add(1, Ordering::SeqCst);
        context.return_value(json!(value));
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("Protected workbench")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.drops.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

fn counters(
    access: Arc<Access>,
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/t/{tenant}", access)
        .tenant_parameter("tenant")
        .page("work", "Workbench", move || Counter {
            calls: calls.clone(),
            drops: drops.clone(),
        })
        .register(&runtime)
        .unwrap();
    runtime
}

#[tokio::test]
async fn denied_panel_and_wrong_tenant_never_construct_the_page() {
    let access = Arc::new(Access::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let runtime = counters(access.clone(), calls.clone(), Arc::default());
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    assert!(matches!(
        runtime.mount("/t/alpha/work", None, viewer.clone()).await,
        Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Forbidden
    ));
    access.0.store(true, Ordering::SeqCst);
    assert!(matches!(
        runtime.mount("/t/beta/work", None, viewer.clone()).await,
        Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Forbidden
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let page = runtime.mount("/t/alpha/work", None, viewer).await.unwrap();
    assert!(page.html.__rendered().contains("Protected workbench"));
    assert!(page.html.__rendered().contains("kxed-fly"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn revocation_precedes_synchronous_query_creation_and_cleans_up() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = counters(access.clone(), calls.clone(), drops.clone());
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let page = runtime
        .mount("/t/alpha/work", None, viewer.clone())
        .await
        .unwrap();
    let mut query = message(&page, "read", 0, vec![], vec![call("read", vec![])]);
    query.kind = ClientKind::Query;
    assert_eq!(
        runtime
            .handle(query.clone(), &viewer)
            .await
            .unwrap()
            .returns,
        [json!(1)]
    );
    access.0.store(false, Ordering::SeqCst);
    // 已成功查询的重放也必须重新授权，不能从去重缓存继续读出旧结果。
    let denied = LiveError::forbidden("Panel access denied");
    assert_eq!(
        runtime.handle(query, &viewer).await,
        Err(RuntimeError::Component(denied))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    runtime.shutdown().await.unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn revoked_event_clears_content_without_dispatching() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let calls = Arc::new(AtomicUsize::new(0));
    let runtime = counters(access.clone(), calls.clone(), Arc::default());
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let page = runtime
        .mount("/t/alpha/work", None, viewer.clone())
        .await
        .unwrap();
    access.0.store(false, Ordering::SeqCst);
    let result = runtime
        .handle(
            message(&page, "write", 0, vec![], vec![call("write", vec![])]),
            &viewer,
        )
        .await
        .unwrap();
    let rendered = serde_json::to_string(&result.effects).unwrap();
    assert!(!rendered.contains("Protected workbench"));
    assert!(rendered.contains("Panel access denied"));
    assert!(rendered.contains("data-status=\\\"403\\\""), "{rendered}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// 前 N 次授权返回 `Err`，模拟会话存储超时，之后放行。
struct Flaky(AtomicUsize);

impl PanelAccess for Flaky {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        let failing = self
            .0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        Box::pin(async move {
            if failing {
                Err("Session store timed out".to_string())
            } else {
                Ok(true)
            }
        })
    }
}

#[tokio::test]
async fn an_access_error_rejects_one_event_without_clearing_the_page() {
    let access = Arc::new(Flaky(AtomicUsize::new(0)));
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::default();
    let (page_calls, page_drops) = (calls.clone(), drops.clone());
    Panel::new("admin", "/t/{tenant}", access.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", move || Counter {
            calls: page_calls.clone(),
            drops: page_drops.clone(),
        })
        .register(&runtime)
        .unwrap();
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let page = runtime
        .mount("/t/alpha/work", None, viewer.clone())
        .await
        .unwrap();
    access.0.store(1, Ordering::SeqCst);
    let failed = runtime
        .handle(
            message(&page, "write", 0, vec![], vec![call("write", vec![])]),
            &viewer,
        )
        .await
        .unwrap();
    assert!(failed.error.is_some());
    assert!(serde_json::to_string(&failed.effects)
        .unwrap()
        .contains("Protected workbench"));
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    let retried = runtime
        .handle(
            message(
                &page,
                "retry",
                failed.revision,
                vec![],
                vec![call("write", vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(retried.error, None);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn resource_routes_and_writes_retain_the_panel_tenant() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let notes = Notes::seed();
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    notes.require_viewer(viewer.clone());
    let runtime = LivecellRuntime::default();
    let resource = notes.clone();
    Panel::new("admin", "/t/{tenant}", access)
        .tenant_parameter("tenant")
        .resource(move || resource.clone())
        .register(&runtime)
        .unwrap();
    let list = runtime
        .mount("/t/alpha/notes", None, viewer.clone())
        .await
        .unwrap();
    assert!(list.html.__rendered().contains("/t/alpha/notes/1/edit"));
    let create = runtime
        .mount("/t/alpha/notes/create", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .handle(
            message(
                &create,
                "save",
                0,
                vec![update("field:title", json!("Scoped note"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note", "Scoped note"]);
    notes.set_access(ResourceAccess::none());
    let denied = runtime.mount("/t/alpha/notes", None, viewer).await.unwrap();
    assert!(!denied.html.__rendered().contains("Scoped note"));
    assert!(!denied.html.__rendered().contains("href=\"/t/alpha/notes\""));
}

/// 记录每次 `allows_paths` 收到的路径数；单条 `allows` 被调用说明页面绕过了批量裁决。
#[derive(Default)]
struct Batches(std::sync::Mutex<Vec<usize>>);

impl PanelAccess for Batches {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        Box::pin(async { Err("single-path decision".to_string()) })
    }

    fn allows_paths<'a>(
        &'a self,
        _: &'a str,
        _: &'a Viewer,
        paths: &'a [String],
    ) -> PanelFuture<'a, Vec<bool>> {
        self.0.lock().unwrap().push(paths.len());
        Box::pin(async move { Ok(vec![true; paths.len()]) })
    }
}

#[tokio::test]
async fn page_and_navigation_share_one_access_decision_per_mount_and_event() {
    let access = Arc::new(Batches::default());
    let runtime = LivecellRuntime::default();
    let page = || Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    };
    Panel::new("admin", "/admin", access.clone())
        .page("a", "A", page)
        .page("b", "B", page)
        .page("c", "C", page)
        .register(&runtime)
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/admin/a", None, viewer.clone())
        .await
        .unwrap();
    let result = runtime
        .handle(
            message(&mounted, "write", 0, vec![], vec![call("write", vec![])]),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(result.error, None);
    assert_eq!(*access.0.lock().unwrap(), [4, 4]);
}

#[test]
fn duplicate_paths_and_unbound_tenant_parameters_fail_registration() {
    let runtime = LivecellRuntime::default();
    let page = || Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    };
    assert!(matches!(
        Panel::new("admin", "/admin", Arc::new(Access::default()))
            .page("work", "Work", page)
            .page("work", "Again", page)
            .register(&runtime),
        Err(MountError::DuplicatePath(_))
    ));
    assert!(matches!(
        Panel::new("admin", "/admin", Arc::new(Access::default()))
            .tenant_parameter("tenant")
            .page("work", "Work", page)
            .register(&runtime),
        Err(MountError::InvalidPath)
    ));
}

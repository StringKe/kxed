//! 授权撤销：拒绝的 Panel 与错误租户不构造页面，撤销后的查询、事件与 publish 都重新裁决。

use super::{counters, Access, WORK_TOPIC};
use crate::sdui::{LiveError, LiveErrorKind, MountError, RuntimeError, Viewer};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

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
    assert!(page.html.contains("Protected workbench"));
    assert!(page.html.contains("kxed-fly"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn revocation_precedes_synchronous_query_creation_and_cleans_up() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = counters(access.clone(), calls.clone(), drops.clone());
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let mut page = runtime.test("/t/alpha/work", viewer).await.unwrap();
    assert_eq!(page.query("read", []).await.unwrap().returns, [json!(1)]);
    access.0.store(false, Ordering::SeqCst);
    // 已成功查询的重放也必须重新授权，不能从去重缓存继续读出旧结果。
    let denied = LiveError::forbidden("Panel access denied");
    assert_eq!(page.resend().await, Err(RuntimeError::Component(denied)));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    runtime.shutdown().await.unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn published_messages_reach_the_page_only_while_the_panel_allows_it() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = counters(access.clone(), calls.clone(), drops.clone());
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let mut page = runtime.test("/t/alpha/work", viewer).await.unwrap();

    // 页锁按排队先后发放，publish 之后的命令一定排在 info 之后执行。
    assert_eq!(runtime.publish(WORK_TOPIC, "ping", ()).await.unwrap(), 1);
    page.call("write", []).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    access.0.store(false, Ordering::SeqCst);
    assert_eq!(runtime.publish(WORK_TOPIC, "ping", ()).await.unwrap(), 1);
    let second = page.call("write", []).await;
    assert_eq!(second.unwrap_err(), RuntimeError::PageNotFound);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.metrics_snapshot().pages, 0);
}

#[tokio::test]
async fn revoked_event_clears_content_without_dispatching() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let calls = Arc::new(AtomicUsize::new(0));
    let runtime = counters(access.clone(), calls.clone(), Arc::default());
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let mut page = runtime.test("/t/alpha/work", viewer).await.unwrap();
    access.0.store(false, Ordering::SeqCst);
    let result = page.call("write", []).await.unwrap();
    let rendered = serde_json::to_string(&result.effects).unwrap();
    assert!(!rendered.contains("Protected workbench"));
    assert!(rendered.contains("Panel access denied"));
    assert!(rendered.contains("data-status=\\\"403\\\""), "{rendered}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

struct SitePage {
    site_allowed: Arc<AtomicBool>,
    drops: Arc<AtomicUsize>,
    component_clear_flag: bool,
}

impl crate::sdui::LiveComponent for SitePage {
    async fn event(
        &mut self,
        event: crate::sdui::ComponentEvent,
        _: &mut crate::sdui::EventCtx<'_>,
    ) -> crate::sdui::LiveResult {
        if event.target == "bad_input" {
            return Err(LiveError::invalid("invalid payload"));
        }
        if !self.site_allowed.load(Ordering::SeqCst) {
            return Err(LiveError::forbidden("Site alpha revoked"));
        }
        Ok(())
    }

    fn should_clear_on_forbidden_event(&self) -> bool {
        self.component_clear_flag
    }

    fn render(&self, _: crate::sdui::RenderCtx<'_>) -> impl crate::sdui::RenderSsr {
        "Site alpha workbench"
    }

    async fn drop_component(&mut self) -> crate::sdui::LiveResult {
        self.drops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn default_inner_forbidden_event_keeps_component_and_receipt() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let site_allowed = Arc::new(AtomicBool::new(true));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = crate::sdui::LivecellRuntime::default();
    super::Panel::new("admin", "/admin", access)
        .page("site", "Site", {
            let site_allowed = site_allowed.clone();
            let drops = drops.clone();
            move || SitePage {
                site_allowed: site_allowed.clone(),
                drops: drops.clone(),
                component_clear_flag: false,
            }
        })
        .register(&runtime)
        .unwrap();

    let mut page = runtime
        .test("/admin/site", Viewer::authenticated("alice"))
        .await
        .unwrap();
    site_allowed.store(false, Ordering::SeqCst);
    let result = page.call("save", []).await.unwrap();
    let error = result
        .error
        .as_ref()
        .expect("must preserve forbidden receipt");
    assert_eq!(error.code, "component_forbidden");
    assert_eq!(error.message, "Site alpha revoked");
    let rendered = serde_json::to_string(&result.effects).unwrap();
    assert!(
        rendered.contains("Site alpha workbench"),
        "default behavior must keep inner component: {rendered}"
    );
    assert_eq!(drops.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn page_option_clears_inner_to_forbidden_view_and_preserves_receipt_and_nav() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let site_allowed = Arc::new(AtomicBool::new(true));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = crate::sdui::LivecellRuntime::default();
    super::Panel::new("admin", "/admin", access)
        .page("site", "Site", {
            let site_allowed = site_allowed.clone();
            let drops = drops.clone();
            move || SitePage {
                site_allowed: site_allowed.clone(),
                drops: drops.clone(),
                component_clear_flag: false,
            }
        })
        .clear_on_forbidden_event()
        .page("other", "Other Page", || super::Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .register(&runtime)
        .unwrap();

    let mut page = runtime
        .test("/admin/site", Viewer::authenticated("alice"))
        .await
        .unwrap();
    // 非 Forbidden 错误不会清空内页。
    let invalid = page.call("bad_input", []).await.unwrap();
    assert_eq!(invalid.error.as_ref().unwrap().code, "component_invalid");
    assert_eq!(drops.load(Ordering::SeqCst), 0);

    // 中途撤权后再点一次：内页变为 ResultView::forbidden，拒绝回执与侧栏导航均保留。
    site_allowed.store(false, Ordering::SeqCst);
    let denied = page.call("save", []).await.unwrap();
    let error = denied
        .error
        .as_ref()
        .expect("must preserve forbidden receipt");
    assert_eq!(error.code, "component_forbidden");
    assert_eq!(error.message, "Site alpha revoked");
    let rendered = serde_json::to_string(&denied.effects).unwrap();
    assert!(!rendered.contains("Site alpha workbench"), "{rendered}");
    assert!(rendered.contains("data-status=\\\"403\\\""), "{rendered}");
    assert!(rendered.contains("Site alpha revoked"), "{rendered}");
    assert!(
        rendered.contains("Other Page"),
        "shell navigation should remain accessible: {rendered}"
    );
    assert_eq!(drops.load(Ordering::SeqCst), 1);

    // 清空后再次触发事件仍保持拒权回执且不恢复旧组件。
    let follow_up = page.call("save", []).await.unwrap();
    assert_eq!(
        follow_up.error.as_ref().unwrap().code,
        "component_forbidden"
    );
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn component_option_clears_inner_to_forbidden_view_without_panel_flag() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let site_allowed = Arc::new(AtomicBool::new(true));
    let drops = Arc::new(AtomicUsize::new(0));
    let runtime = crate::sdui::LivecellRuntime::default();
    super::Panel::new("admin", "/admin", access)
        .page("site", "Site", {
            let site_allowed = site_allowed.clone();
            let drops = drops.clone();
            move || SitePage {
                site_allowed: site_allowed.clone(),
                drops: drops.clone(),
                component_clear_flag: true,
            }
        })
        .register(&runtime)
        .unwrap();

    let mut page = runtime
        .test("/admin/site", Viewer::authenticated("alice"))
        .await
        .unwrap();
    site_allowed.store(false, Ordering::SeqCst);
    let denied = page.call("save", []).await.unwrap();
    let error = denied
        .error
        .as_ref()
        .expect("must preserve forbidden receipt");
    assert_eq!(error.code, "component_forbidden");
    assert_eq!(error.message, "Site alpha revoked");
    let rendered = serde_json::to_string(&denied.effects).unwrap();
    assert!(!rendered.contains("Site alpha workbench"), "{rendered}");
    assert!(rendered.contains("data-status=\\\"403\\\""), "{rendered}");
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

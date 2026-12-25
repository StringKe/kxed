//! 授权裁决的形状：暂时故障只拒绝一次事件，页面与导航每次 mount 与事件共用一次批量裁决。

use super::{Counter, Flaky};
use crate::fly::panel::{Panel, PanelAccess};
use crate::sdui::{LivecellRuntime, Viewer};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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
    let mut page = runtime.test("/t/alpha/work", viewer).await.unwrap();
    access.0.store(1, Ordering::SeqCst);
    let failed = page.call("write", []).await.unwrap();
    assert!(failed.error.is_some());
    assert!(
        serde_json::to_string(&failed.effects)
            .unwrap()
            .contains("Protected workbench")
    );
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    let retried = page.call("write", []).await.unwrap();
    assert_eq!(retried.error, None);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// 记录每次 `allows_paths` 收到的路径数；单条 `allows` 被调用说明页面绕过了批量裁决。
#[derive(Default)]
struct Batches(std::sync::Mutex<Vec<usize>>);

impl PanelAccess for Batches {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Err("single-path decision".to_string())
    }

    async fn allows_paths(
        &self,
        _: &str,
        _: &Viewer,
        paths: &[String],
    ) -> Result<Vec<bool>, String> {
        self.0.lock().unwrap().push(paths.len());
        Ok(vec![true; paths.len()])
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
    let mut page = runtime.test("/admin/a", viewer).await.unwrap();
    let result = page.call("write", []).await.unwrap();
    assert_eq!(result.error, None);
    assert_eq!(*access.0.lock().unwrap(), [4, 4]);
}

#[derive(Default)]
struct SplitAccess {
    allowed: std::sync::atomic::AtomicBool,
    single_paths: std::sync::Mutex<Vec<String>>,
    batch_counts: std::sync::Mutex<Vec<usize>>,
}

impl SplitAccess {
    fn allowing() -> Arc<Self> {
        Arc::new(Self {
            allowed: std::sync::atomic::AtomicBool::new(true),
            ..Self::default()
        })
    }
}

impl PanelAccess for SplitAccess {
    async fn allows(&self, _: &str, _: &Viewer, path: &str) -> Result<bool, String> {
        self.single_paths.lock().unwrap().push(path.to_string());
        Ok(self.allowed.load(Ordering::SeqCst))
    }

    async fn allows_paths(
        &self,
        _: &str,
        _: &Viewer,
        paths: &[String],
    ) -> Result<Vec<bool>, String> {
        self.batch_counts.lock().unwrap().push(paths.len());
        Ok(vec![self.allowed.load(Ordering::SeqCst); paths.len()])
    }
}

#[tokio::test]
async fn field_update_checks_current_page_without_recomputing_sidebar_navigation() {
    let access = SplitAccess::allowing();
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
    let mut page = runtime.test("/admin/a", viewer).await.unwrap();
    assert_eq!(*access.batch_counts.lock().unwrap(), [4]);
    assert!(access.single_paths.lock().unwrap().is_empty());

    page.set("field:title", serde_json::json!("draft"))
        .sync()
        .await
        .unwrap();
    assert_eq!(*access.batch_counts.lock().unwrap(), [4]);
    assert_eq!(*access.single_paths.lock().unwrap(), ["/admin/a"]);

    access.allowed.store(false, Ordering::SeqCst);
    let denied = page
        .set("field:title", serde_json::json!("after-revoke"))
        .sync()
        .await
        .unwrap();
    assert!(
        !serde_json::to_string(&denied.effects)
            .unwrap()
            .contains("Protected workbench"),
        "revoked viewer must clear inner page even on pure field update"
    );
}

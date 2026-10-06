//! 授权裁决的形状：暂时故障只拒绝一次事件，页面与导航每次 mount 与事件共用一次批量裁决。

use super::{Counter, Flaky};
use crate::panel::{Panel, PanelAccess, PanelFuture};
use crate::resource::tests::{call, message};
use kxed_livecell_sdui::{LivecellRuntime, Viewer};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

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

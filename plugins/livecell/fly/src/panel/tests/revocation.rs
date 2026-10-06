//! 授权撤销：拒绝的 Panel 与错误租户不构造页面，撤销后的查询与事件都重新裁决并清空内容。

use super::{counters, Access};
use crate::resource::tests::{call, message};
use kxed_livecell_sdui::{ClientKind, LiveError, LiveErrorKind, MountError, RuntimeError, Viewer};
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

//! 导航裁决的期限：卡住的权限服务按 `NAVIGATION_DECISION_TIMEOUT` 结束，页面不等到 Livecell 的 `command_timeout`。
//! 暂停的时钟在运行时空闲时直接拨到期限；修复前同一用例会以 mount 超时结束。

use super::{Access, Counter};
use crate::panel::{Panel, PanelAccess};
use crate::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use kxed_livecell_sdui::{LiveErrorKind, LivecellRuntime, MountError, Schema, Viewer};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// 权限查询一直不返回的 Resource。
struct Stalled;

impl ResourceContract for Stalled {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/stalled")
    }

    fn label() -> String {
        "Stalled".to_string()
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        std::future::pending().await
    }

    async fn find(&self, _viewer: &Viewer, _id: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Stalled record not found"))
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &u64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, _id: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

fn workbench() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

/// 一个 Resource 的可见性裁决到期只隐藏这一条，其余条目与当前页照常出页。
#[tokio::test(start_paused = true)]
async fn a_stalled_resource_visibility_check_hides_only_its_entry() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", "Workbench", workbench)
        .resource(|| Stalled)
        .register(&runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.__rendered();
    assert!(html.contains("Protected workbench"), "{html}");
    assert!(html.contains("href=\"/admin/work\""), "{html}");
    assert!(!html.contains("href=\"/admin/stalled\""), "{html}");
}

/// 批量裁决一直不返回的 Panel 权限服务。
struct Hanging;

impl PanelAccess for Hanging {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        std::future::pending().await
    }
}

/// 当前页与导航的那一批裁决到期按暂时故障处理：mount 回可重试的 Unavailable，不放行，也不以 mount 超时结束。
#[tokio::test(start_paused = true)]
async fn a_stalled_panel_access_batch_is_a_retryable_unavailable_mount() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Hanging))
        .page("work", "Workbench", workbench)
        .register(&runtime)
        .unwrap();
    let mounted = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await;
    assert!(
        matches!(
            &mounted,
            Err(MountError::Component(error))
                if error.kind() == LiveErrorKind::Unavailable
                    && error.detail().contains("Panel access decision timed out")
        ),
        "{:?}",
        mounted.err()
    );
    assert_eq!(runtime.metrics_snapshot().mount_timeouts, 0);
}

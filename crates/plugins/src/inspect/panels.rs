//! `InspectPlugin` 与 `TraceRegistry` 桥接：复用并共享各插件向 `DebugBar` 自报的诊断面板数据。

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use kxed_core::debug_trace::{
    DebugTraceLimits, DebugTraceSession, DebugTraceSnapshot, TracePanelDescriptor,
    TracePanelSnapshot, TraceRegistry, TraceThresholds, current_session, scope,
};
use kxed_core::request::RequestContext;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// 单个诊断面板快照（与 `DebugBar` 使用同一套 `TracePanelDescriptor` / `TracePanelSnapshot` 契约）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InspectedPanelPayload {
    pub descriptor: TracePanelDescriptor,
    pub snapshot: TracePanelSnapshot,
}

/// 单次请求的 `TraceRegistry` 聚合面板诊断快照，按 `request_id` 与 `InspectedRequest` 关联。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InspectedPanelTrace {
    pub request_id: String,
    pub method: String,
    pub route: String,
    pub status: u16,
    pub duration_us: u64,
    pub recorded_at_ms: u64,
    pub panels: Vec<InspectedPanelPayload>,
}

/// 进程内有界环形缓冲：保存最近业务请求经 `TraceRegistry` 封存的插件诊断面板数据。
pub struct InspectedPanels {
    capacity: usize,
    entries: Mutex<VecDeque<Arc<InspectedPanelTrace>>>,
}

impl InspectedPanels {
    pub(crate) fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            entries: Mutex::new(VecDeque::with_capacity(capacity.min(256))),
        }
    }

    pub fn push(&self, trace: InspectedPanelTrace) {
        let mut guard = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        while guard.len() >= self.capacity {
            guard.pop_front();
        }
        guard.push_back(Arc::new(trace));
    }

    /// 查找指定 `request_id` 最新一条封存的诊断面板快照。
    pub fn find_by_request_id(&self, request_id: &str) -> Option<Arc<InspectedPanelTrace>> {
        let guard = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .iter()
            .rev()
            .find(|item| item.request_id == request_id)
            .cloned()
    }

    /// 按最新优先返回诊断面板快照，可按 `request_id` 精确筛选。
    pub fn list(&self, request_id: Option<&str>, limit: usize) -> Vec<Arc<InspectedPanelTrace>> {
        let guard = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .iter()
            .rev()
            .filter(|item| request_id.is_none_or(|id| item.request_id == id))
            .take(limit.clamp(1, 200))
            .cloned()
            .collect()
    }
}

/// 使用 `TraceRegistry` 封存 `DebugTraceSnapshot` 中的非空面板数据。
pub(crate) fn seal_panels(
    snapshot: DebugTraceSnapshot,
    registry: &TraceRegistry,
    thresholds: &TraceThresholds,
) -> InspectedPanelTrace {
    let recorded_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let mut panels = Vec::new();
    let mut seen = BTreeSet::new();

    for descriptor in registry.panels() {
        let id = descriptor.id.to_string();
        seen.insert(id.clone());
        let Some(entries) = snapshot.panels.get(&id).filter(|list| !list.is_empty()) else {
            continue;
        };
        let panel_snapshot = registry.summarize_panel(&id, entries, thresholds);
        panels.push(InspectedPanelPayload {
            descriptor,
            snapshot: panel_snapshot,
        });
    }

    for (id, entries) in &snapshot.panels {
        if seen.contains(id) || entries.is_empty() {
            continue;
        }
        let descriptor =
            TracePanelDescriptor::new(id.clone(), format!("debug-panel-{id}"), id.clone());
        let panel_snapshot = registry.summarize_panel(id, entries, thresholds);
        panels.push(InspectedPanelPayload {
            descriptor,
            snapshot: panel_snapshot,
        });
    }

    InspectedPanelTrace {
        request_id: snapshot.request_id,
        method: snapshot.method,
        route: snapshot.route,
        status: snapshot.status,
        duration_us: snapshot.duration_us,
        recorded_at_ms,
        panels,
    }
}

/// 请求钩子中间件：复用已有 `DebugBar` 调试会话或开启轻量 `DebugTraceSession`，请求结束后经 `TraceRegistry` 封存面板快照。
pub(crate) async fn trace_middleware(
    registry: Arc<TraceRegistry>,
    panels: Arc<InspectedPanels>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(existing) = current_session() {
        let response = next.run(request).await;
        existing.set_response_meta(response.status().as_u16(), 0);
        let thresholds = existing.thresholds();
        let sealed = seal_panels(existing.snapshot(), &registry, &thresholds);
        if !sealed.panels.is_empty() {
            panels.push(sealed);
        }
        return response;
    }

    let request_id = request
        .extensions()
        .get::<RequestContext>()
        .map(|ctx| ctx.request_id().to_owned())
        .unwrap_or_default();
    let method = request.method().as_str().to_owned();
    let route = request.uri().path().to_owned();
    let thresholds = TraceThresholds::default();
    let session = Arc::new(DebugTraceSession::new(
        format!("inspect-{request_id}"),
        "inspect:local".to_owned(),
        "/inspect".to_owned(),
        "en".to_owned(),
        method,
        route,
        request_id,
        DebugTraceLimits::default(),
        thresholds,
    ));

    let response = scope(Arc::clone(&session), next.run(request)).await;
    session.set_response_meta(response.status().as_u16(), 0);
    let sealed = seal_panels(session.snapshot(), &registry, &thresholds);
    if !sealed.panels.is_empty() {
        panels.push(sealed);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspect::InspectPlugin;
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use http_body_util::BodyExt as _;
    use kxed_core::debug_trace::{TraceContributor, TraceEntry, TracePanelCategory, record};
    use kxed_core::testing::PluginHarness;
    use kxed_core::{AppErrCode, ManagementRoutes};
    use serde_json::Value;
    use tower::ServiceExt as _;

    struct SampleContributor;

    impl TraceContributor for SampleContributor {
        fn panels(&self) -> Vec<TracePanelDescriptor> {
            vec![
                TracePanelDescriptor::new("sample", "debug-panel-sample", "Sample")
                    .with_category(TracePanelCategory::Custom)
                    .with_order(40),
            ]
        }
    }

    #[tokio::test]
    async fn inspect_http_rejects_bad_query_via_app_err_and_exposes_trace_registry_panels() {
        let app_routes = Router::new().route(
            "/work",
            get(|| async {
                record(TraceEntry::new("sample", "sample.op", "ran-check").with_duration_us(500));
                "ok"
            }),
        );
        let mut running = PluginHarness::new()
            .config_override("inspect.enabled", true)
            .plugin(InspectPlugin::new())
            .boot_http(app_routes, None)
            .await
            .expect("boot inspect");

        let registry = TraceRegistry::for_state(&running.app_state()).unwrap();
        registry.register(Arc::new(SampleContributor));

        // 触发一次业务请求，验证 Inspect 自动经 TraceRegistry 采集并封存面板。
        let biz = running.http().unwrap();
        let ok = biz
            .oneshot(Request::get("/work").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);

        let mgmt = running
            .state::<ManagementRoutes>()
            .unwrap()
            .seal()
            .unwrap()
            .0;

        // 1. 裸 400 已改走 AppErr：带标准 status 与 AppErrCode extension。
        let bad = mgmt
            .clone()
            .oneshot(
                Request::get("/inspect/requests?limit=0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            bad.extensions().get::<AppErrCode>().map(AppErrCode::as_str),
            Some("invalid_query")
        );
        let bad_body: Value =
            serde_json::from_slice(&bad.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(bad_body["error"], "invalid_query");
        assert_eq!(bad_body["status"], 400);

        // 2. GET /inspect/panels 暴露 TraceRegistry 描述符与已采集的 sample 面板快照。
        let panels_res = mgmt
            .oneshot(Request::get("/inspect/panels").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(panels_res.status(), StatusCode::OK);
        let payload: Value =
            serde_json::from_slice(&panels_res.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(
            payload["descriptors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["id"] == "sample")
        );
        let traces = payload["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0]["panels"][0]["descriptor"]["id"], "sample");
        assert_eq!(traces[0]["panels"][0]["snapshot"]["count"], 1);

        running.shutdown().await.unwrap();
    }
}

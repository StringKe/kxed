use super::*;

#[test]
fn set_diagnostic_stores_structured_alert_for_single_take() {
    let store = ResourceFeedbackStore::new();
    let alice = operator("alice", "sess-diag");
    let diagnostic = ActionDiagnostic::unhealthy("站点连通性探活失败")
        .status_code(503)
        .latency_ms(412)
        .upstream_error("gateway timeout")
        .suggestion("请确认上游服务状态与出口白名单");

    assert!(store.set_diagnostic(&alice, &diagnostic));
    let html = store
        .take(&alice)
        .expect("diagnostic alert should be taken once")
        .render_to_string();
    assert!(html.contains("站点连通性探活失败"));
    assert!(html.contains("HTTP 503"));
    assert!(html.contains("412 ms"));
    assert!(html.contains("gateway timeout"));
    assert!(html.contains("请确认上游服务状态与出口白名单"));
    assert!(store.take(&alice).is_none());
}

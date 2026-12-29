use super::*;

#[test]
fn healthy_diagnostic_formats_status_code_latency_and_details() {
    let diag = ActionDiagnostic::healthy("下游站点 9Nice 实时探活")
        .status_code(200)
        .latency(Duration::from_millis(84))
        .detail("能力", "建号 / 查号")
        .detail("授权", "members:read");

    assert_eq!(diag.health, DiagnosticHealth::Healthy);
    assert_eq!(diag.status_code, Some(200));
    assert_eq!(diag.latency_ms, Some(84));
    assert_eq!(diag.notification_level(), LEVEL_SUCCESS);
    assert_eq!(
        diag.summary_line(),
        "状态：正常（HTTP 200） · 耗时：84 ms · 能力：建号 / 查号 · 授权：members:read"
    );
    assert_eq!(diag.format_description(), diag.summary_line());

    let html = diag.to_alert().render_to_string();
    assert!(html.contains("下游站点 9Nice 实时探活"));
    assert!(html.contains("HTTP 200"));
    assert!(html.contains("84 ms"));
    assert!(html.contains("建号 / 查号"));
}

#[test]
fn unhealthy_diagnostic_includes_upstream_error_and_suggestion() {
    let diag = ActionDiagnostic::unhealthy("代理节点探活失败")
        .status_code(502)
        .latency_ms(3012)
        .upstream_error("  upstream connection reset by peer  ")
        .suggestion("检查出口节点白名单与目标站防火墙策略")
        .detail("   ", "忽略空键")
        .detail("节点", "   ");

    assert_eq!(diag.health, DiagnosticHealth::Unhealthy);
    assert_eq!(diag.health.color(), Color::Danger);
    assert_eq!(diag.notification_level(), LEVEL_DANGER);
    assert_eq!(
        diag.upstream_error.as_deref(),
        Some("upstream connection reset by peer")
    );
    assert!(diag.details.is_empty());
    assert_eq!(
        diag.format_description(),
        "状态：异常（HTTP 502） · 耗时：3012 ms\n上游错误：upstream connection reset by peer\n修复建议：检查出口节点白名单与目标站防火墙策略"
    );
    assert_eq!(
        diag.to_notification_text(),
        "代理节点探活失败 | 状态：异常（HTTP 502） · 耗时：3012 ms | 上游错误：upstream connection reset by peer | 修复建议：检查出口节点白名单与目标站防火墙策略"
    );
}

#[test]
fn degraded_and_unknown_diagnostics_map_to_expected_levels_and_labels() {
    let degraded = ActionDiagnostic::degraded("上游响应较慢")
        .status_label("高延迟")
        .latency_ms(1850)
        .maybe_upstream_error(Some("   "))
        .maybe_suggestion(Some("建议切换备用出口"));
    assert_eq!(degraded.health.token(), "degraded");
    assert_eq!(degraded.health.alert_kind(), AlertKind::Warning);
    assert_eq!(degraded.notification_level(), LEVEL_WARNING);
    assert_eq!(degraded.upstream_error, None);
    assert_eq!(
        degraded.format_description(),
        "状态：高延迟 · 耗时：1850 ms\n修复建议：建议切换备用出口"
    );

    let unknown = ActionDiagnostic::unknown("资金通道未探测")
        .maybe_status_code(None)
        .maybe_latency_ms(None)
        .suggestion("请先在接入目标中配置专用测试会员");
    assert_eq!(unknown.health.token(), "unknown");
    assert_eq!(unknown.health.alert_kind(), AlertKind::Info);
    assert_eq!(unknown.health.color(), Color::Gray);
    assert_eq!(unknown.notification_level(), LEVEL_INFO);
    let alert: Alert = unknown.into();
    let html = alert.render_to_string();
    assert!(html.contains("资金通道未探测"));
    assert!(html.contains("状态：未知"));
    assert!(html.contains("请先在接入目标中配置专用测试会员"));
}

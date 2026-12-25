//! `SecurityPlugin` 自报 `security` trace 面板：向 DebugBar/Inspect 暴露限流、CSRF、WebSocket Origin 与边界守卫决策。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, TraceWarning, record_with,
};

pub(crate) const SECURITY_PANEL_ID: &str = "security";

/// `SecurityPlugin` 向 `TraceRegistry` 注册的安全决策面板贡献者。
pub(crate) struct SecurityTraceContributor;

impl TraceContributor for SecurityTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(SECURITY_PANEL_ID, "debug-panel-security", "Security")
                .with_category(TracePanelCategory::Security)
                .with_order(30)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("guard", "debug-col-op", "Guard")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("decision", "debug-col-decision", "Decision")
                        .with_format(TraceColumnFormat::Status),
                    TraceColumnSpec::new("reason", "debug-col-summary", "Reason")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("detail", "debug-col-detail", "Detail")
                        .with_format(TraceColumnFormat::Text),
                ]),
        ]
    }

    fn summarize(
        &self,
        _panel_id: &str,
        entries: &[TraceEntry],
        _thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let mut total_us = 0_u64;
        let mut blocked = 0_usize;
        let mut warnings = Vec::new();
        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            let decision = entry
                .fields
                .get("decision")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if matches!(decision, "Reject" | "Limited" | "Unavailable") {
                blocked += 1;
                let guard = entry
                    .fields
                    .get("guard")
                    .and_then(|value| value.as_str())
                    .unwrap_or("security");
                let reason = entry
                    .fields
                    .get("reason")
                    .and_then(|value| value.as_str())
                    .unwrap_or("blocked");
                warnings.push(TraceWarning {
                    code: format!("security_{reason}").into(),
                    message: format!("Security guard `{guard}` blocked request ({reason})"),
                    severity: TraceSeverity::Warn,
                    detail: entry
                        .fields
                        .get("detail")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned),
                });
            }
        }
        let severity = if blocked > 0 {
            TraceSeverity::Warn
        } else {
            TraceSeverity::Normal
        };
        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-decision".into(),
                default_label: "Checks".into(),
                value: entries.len().to_string(),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-errors".into(),
                default_label: "Blocked".into(),
                value: blocked.to_string(),
                severity,
            },
        ];
        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity,
            cards,
            warnings,
            groups: Vec::new(),
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_decision(
    guard: &'static str,
    decision: &'static str,
    reason: &'static str,
    detail: impl FnOnce() -> String,
    severity: TraceSeverity,
) {
    record_with(|| {
        let detail = detail();
        TraceEntry::new(
            SECURITY_PANEL_ID,
            format!("security.{guard}"),
            format!("{guard} -> {decision} ({reason})"),
        )
        .with_severity(severity)
        .with_field("guard", guard)
        .with_field("decision", decision)
        .with_field("reason", reason)
        .with_field("detail", detail)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::debug_trace::{DebugTraceLimits, DebugTraceSession, scope};
    use std::sync::Arc;

    #[tokio::test]
    async fn security_trace_contributor_records_and_summarizes_decisions() {
        let session = Arc::new(DebugTraceSession::new(
            "trace-1".into(),
            "dev".into(),
            "/_debug_bar".into(),
            "en".into(),
            "POST".into(),
            "/submit".into(),
            "req-1".into(),
            DebugTraceLimits::default(),
            TraceThresholds::default(),
        ));
        scope(Arc::clone(&session), async {
            record_decision(
                "csrf",
                "Allow",
                "same_origin",
                || "/submit".to_owned(),
                TraceSeverity::Normal,
            );
            record_decision(
                "rate_limit",
                "Limited",
                "rate_limit",
                || "retry_after=1s".to_owned(),
                TraceSeverity::Warn,
            );
            record_decision(
                "websocket_origin",
                "Reject",
                "websocket_origin",
                || "/ws".to_owned(),
                TraceSeverity::Warn,
            );
        })
        .await;

        let snapshot = session.snapshot();
        let entries = snapshot
            .panels
            .get(SECURITY_PANEL_ID)
            .expect("security trace entries");
        let contributor = SecurityTraceContributor;
        let panels = contributor.panels();
        assert_eq!(panels.len(), 1);
        assert_eq!(panels[0].id, SECURITY_PANEL_ID);

        let panel = contributor.summarize(SECURITY_PANEL_ID, entries, &TraceThresholds::default());
        assert_eq!(panel.count, 3);
        assert_eq!(panel.severity, TraceSeverity::Warn);
        assert_eq!(panel.warnings.len(), 2);
        assert!(
            panel
                .warnings
                .iter()
                .any(|warning| warning.code == "security_rate_limit")
        );
        assert!(
            panel
                .warnings
                .iter()
                .any(|warning| warning.code == "security_websocket_origin")
        );
    }
}

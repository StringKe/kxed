//! `SettingsPlugin` 自报 `settings` trace 面板：记录配置组读写与特性开关判定/覆盖变更耗时与脱敏摘要。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, record_with,
};
use std::time::Instant;

pub(crate) const SETTINGS_PANEL_ID: &str = "settings";

/// `SettingsPlugin` 向 `TraceRegistry` 注册的配置与特性开关面板贡献者。
pub(crate) struct SettingsTraceContributor;

impl TraceContributor for SettingsTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(
                SETTINGS_PANEL_ID,
                "debug-panel-settings",
                "Settings & Flags",
            )
            .with_category(TracePanelCategory::Data)
            .with_order(42)
            .with_view(TracePanelView::Table)
            .with_columns(vec![
                TraceColumnSpec::new("op", "debug-col-op", "Operation")
                    .with_format(TraceColumnFormat::Badge),
                TraceColumnSpec::new("target", "debug-col-key", "Target")
                    .with_format(TraceColumnFormat::Code),
                TraceColumnSpec::new("detail", "debug-col-summary", "Detail")
                    .with_format(TraceColumnFormat::Text),
                TraceColumnSpec::new("status", "debug-col-status", "Status")
                    .with_format(TraceColumnFormat::Status),
                TraceColumnSpec::new("duration_us", "debug-col-duration", "Duration")
                    .with_format(TraceColumnFormat::Duration),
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
        let mut writes = 0_usize;
        let mut errors = 0_usize;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.severity == TraceSeverity::Error {
                errors += 1;
            }
            if matches!(
                entry.fields.get("op").and_then(|v| v.as_str()),
                Some("group.save" | "flag.enable" | "flag.disable" | "flag.reset")
            ) {
                writes += 1;
            }
        }

        let severity = if errors > 0 {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-op".into(),
                default_label: "Ops".into(),
                value: entries.len().to_string(),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-writes".into(),
                default_label: "Writes".into(),
                value: writes.to_string(),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-duration".into(),
                default_label: "Duration".into(),
                value: format!("{:.2} ms", (total_us as f64) / 1000.0),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-errors".into(),
                default_label: "Errors".into(),
                value: errors.to_string(),
                severity,
            },
        ];

        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity,
            cards,
            warnings: Vec::new(),
            groups: Vec::new(),
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_op(
    op: &'static str,
    target: &str,
    detail: impl Into<String>,
    started: Instant,
    status: &'static str,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    let detail = detail.into();
    record_with(|| {
        TraceEntry::new(
            SETTINGS_PANEL_ID,
            format!("settings.{op}"),
            target.to_owned(),
        )
        .with_duration_us(duration_us)
        .with_severity(if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        })
        .with_field("op", op)
        .with_field("target", target)
        .with_field("detail", detail)
        .with_field("status", status)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::debug_trace::{DebugTraceLimits, DebugTraceSession, TraceRegistry, scope};
    use std::sync::Arc;

    #[tokio::test]
    async fn settings_contributor_captures_and_summarizes_redacted_ops() {
        let registry = TraceRegistry::new();
        registry.register(Arc::new(SettingsTraceContributor));
        assert!(
            registry
                .panels()
                .iter()
                .any(|panel| panel.id == SETTINGS_PANEL_ID)
        );

        let session = Arc::new(DebugTraceSession::new(
            "t1".into(),
            "dev".into(),
            "/_debug".into(),
            "zh-CN".into(),
            "POST".into(),
            "/settings".into(),
            "req-1".into(),
            DebugTraceLimits::default(),
            TraceThresholds::default(),
        ));
        scope(Arc::clone(&session), async {
            record_op("group.read", "billing", "v1", Instant::now(), "ok", false);
            record_op(
                "group.save",
                "billing",
                "v2 (2 keys)",
                Instant::now(),
                "ok",
                false,
            );
            record_op(
                "flag.enable",
                "beta",
                "scope=global",
                Instant::now(),
                "error",
                true,
            );
        })
        .await;

        let raw = session
            .snapshot()
            .panels
            .get(SETTINGS_PANEL_ID)
            .cloned()
            .unwrap_or_default();
        let snap = registry.summarize_panel(SETTINGS_PANEL_ID, &raw, &TraceThresholds::default());
        assert_eq!(snap.count, 3);
        assert_eq!(snap.severity, TraceSeverity::Error);
        assert_eq!(snap.cards[1].value, "2");
        assert_eq!(snap.cards[3].value, "1");
    }
}

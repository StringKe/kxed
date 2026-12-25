//! `NshPlugin` 自报 `nsh` trace 面板：记录 `.nshpkg` 与 App 发布、吊销与清单构建耗时（脱敏）。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, record_with,
};
use std::time::Instant;

pub(crate) const NSH_PANEL_ID: &str = "nsh";

/// `NshPlugin` 向 `TraceRegistry` 注册的 Native Shell 面板贡献者。
pub(crate) struct NshTraceContributor;

impl TraceContributor for NshTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(NSH_PANEL_ID, "debug-panel-nsh", "Native Shell")
                .with_category(TracePanelCategory::Data)
                .with_order(57)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Operation")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("app_id", "debug-col-key", "App")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("channel", "debug-col-summary", "Channel")
                        .with_format(TraceColumnFormat::Badge),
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
        let mut errors = 0_usize;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.severity == TraceSeverity::Error {
                errors += 1;
            }
        }

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-op".into(),
                default_label: "Ops".into(),
                value: entries.len().to_string(),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-duration".into(),
                default_label: "Duration".into(),
                value: format!("{:.2} ms", (total_us as f64) / 1000.0),
                severity: TraceSeverity::Normal,
            },
        ];

        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity: if errors > 0 {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            },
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
    app_id: &str,
    channel: &str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(
            NSH_PANEL_ID,
            format!("nsh.{op}"),
            format!("{app_id}/{channel}"),
        )
        .with_duration_us(duration_us)
        .with_severity(if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        })
        .with_field("op", op)
        .with_field("app_id", app_id)
        .with_field("channel", channel)
        .with_field("status", if failed { "error" } else { "ok" })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nsh_contributor_summarizes_duration_and_errors() {
        let contributor = NshTraceContributor;
        let entries = vec![
            TraceEntry::new(NSH_PANEL_ID, "nsh.publish_package", "app/stable").with_duration_us(80),
            TraceEntry::new(NSH_PANEL_ID, "nsh.build_manifest", "app/stable")
                .with_duration_us(120)
                .with_severity(TraceSeverity::Error),
        ];
        let snap = contributor.summarize(NSH_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.total_duration_us, 200);
        assert_eq!(snap.severity, TraceSeverity::Error);
    }
}

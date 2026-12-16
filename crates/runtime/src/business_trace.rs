//! 运行时业务链路（Procedure / Task / Mesh）自报 `business` trace 面板。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds,
};
#[cfg(feature = "task")]
use std::time::Duration;
use std::time::Instant;

pub(crate) const BUSINESS_PANEL_ID: &str = "business";

/// 运行时向 `TraceRegistry` 注册的业务链路面板贡献者（覆盖 Procedure、Task 与 Mesh 调用）。
pub(crate) struct BusinessTraceContributor;

impl TraceContributor for BusinessTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(BUSINESS_PANEL_ID, "debug-panel-business", "Business")
                .with_category(TracePanelCategory::Core)
                .with_order(15)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Kind")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "Target")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("channel", "debug-col-channel", "Transport")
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
                default_label: "Calls".into(),
                value: entries.len().to_string(),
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
                severity: if errors > 0 {
                    TraceSeverity::Error
                } else {
                    TraceSeverity::Normal
                },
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

#[cfg(feature = "procedure")]
pub(crate) fn record_procedure(
    name: &'static str,
    kind: &'static str,
    transport: &'static str,
    started: Instant,
    error_code: Option<&str>,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        let failed = error_code.is_some();
        TraceEntry::new(BUSINESS_PANEL_ID, "procedure.call", name)
            .with_duration_us(duration_us)
            .with_severity(if failed {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            })
            .with_field("op", kind)
            .with_field("channel", transport)
            .with_field("status", error_code.unwrap_or("ok"))
    });
}

#[cfg(feature = "task")]
pub(crate) fn record_task_submit(
    name: &'static str,
    durable: bool,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(BUSINESS_PANEL_ID, "task.submit", name)
            .with_duration_us(duration_us)
            .with_severity(if failed {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            })
            .with_field("op", "task.submit")
            .with_field("channel", if durable { "durable" } else { "memory" })
            .with_field("status", if failed { "error" } else { "queued" })
    });
}

#[cfg(feature = "task")]
pub(crate) fn record_task_attempt(
    name: &'static str,
    attempt: u32,
    elapsed: Duration,
    succeeded: bool,
) {
    let duration_us = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(BUSINESS_PANEL_ID, "task.attempt", name)
            .with_duration_us(duration_us)
            .with_severity(if succeeded {
                TraceSeverity::Normal
            } else {
                TraceSeverity::Error
            })
            .with_field("op", "task.attempt")
            .with_field("channel", format!("#{attempt}"))
            .with_field("status", if succeeded { "ok" } else { "error" })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn business_contributor_summarizes_errors() {
        let contributor = BusinessTraceContributor;
        let entries = vec![
            TraceEntry::new(BUSINESS_PANEL_ID, "procedure.call", "orders.create")
                .with_duration_us(4_500),
            TraceEntry::new(BUSINESS_PANEL_ID, "task.submit", "send_receipt")
                .with_duration_us(500)
                .with_severity(TraceSeverity::Error),
        ];
        let snap = contributor.summarize(BUSINESS_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.total_duration_us, 5_000);
        assert_eq!(snap.severity, TraceSeverity::Error);
    }
}

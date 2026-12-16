//! Outbox / Notify / DomainEvents 共享自报 `outbox` trace 面板。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds,
};
use std::time::Instant;

pub(crate) const OUTBOX_PANEL_ID: &str = "outbox";

/// `NotifyPlugin` 与 `DomainEventsPlugin` 共同注册的 Outbox/通知面板贡献者（按 ID 自动去重）。
pub(crate) struct OutboxTraceContributor;

impl TraceContributor for OutboxTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(OUTBOX_PANEL_ID, "debug-panel-outbox", "Outbox & Notify")
                .with_category(TracePanelCategory::Integration)
                .with_order(65)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Kind")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("channel", "debug-col-channel", "Channel")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "Event / Name")
                        .with_format(TraceColumnFormat::Code),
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
                default_label: "Deliveries".into(),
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

#[allow(dead_code)]
pub(crate) fn record_event(
    event_type: &'static str,
    op: &'static str,
    channel: &str,
    name: &str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(OUTBOX_PANEL_ID, event_type, name.to_owned())
            .with_duration_us(duration_us)
            .with_severity(if failed {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            })
            .with_field("op", op)
            .with_field("channel", channel)
            .with_field("status", if failed { "error" } else { "ok" })
    });
}

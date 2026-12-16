//! `MeshPlugin` 向 `business` trace 面板上报 Mesh 同步 RPC 与异步通知调用。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds,
};
use std::time::Instant;

const BUSINESS_PANEL_ID: &str = "business";

pub(crate) struct MeshTraceContributor;

impl TraceContributor for MeshTraceContributor {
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
        let total_us = entries
            .iter()
            .fold(0_u64, |acc, e| acc.saturating_add(e.duration_us));
        let errors = entries
            .iter()
            .filter(|e| e.severity == TraceSeverity::Error)
            .count();
        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity: if errors > 0 {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            },
            cards: vec![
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
            ],
            warnings: Vec::new(),
            groups: Vec::new(),
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_mesh(
    op: &'static str,
    peer: &str,
    method: &str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(BUSINESS_PANEL_ID, op, format!("{peer}/{method}"))
            .with_duration_us(duration_us)
            .with_severity(if failed {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            })
            .with_field("op", op)
            .with_field("channel", "mesh")
            .with_field("status", if failed { "error" } else { "ok" })
    });
}

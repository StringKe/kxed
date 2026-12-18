//! `MeshPlugin` 向 `business` trace 面板上报 Mesh 同步 RPC 与异步通知调用。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceThresholds,
};
use std::time::Instant;

const BUSINESS_PANEL_ID: &str = "business";

pub(crate) struct MeshTraceContributor;

#[test]
fn trace_summary_preserves_counts_labels_and_saturated_durations() {
    crate::trace_summary::verify(&MeshTraceContributor, "Calls");
}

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
        crate::trace_summary::summarize(entries, "Calls")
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

//! `WebhookPlugin` 自报 `webhook` trace 面板：记录脱敏后的入队与投递耗时、事件类型与结果状态。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceThresholds,
};
use std::time::Instant;

pub(crate) const WEBHOOK_PANEL_ID: &str = "webhook";

/// `WebhookPlugin` 向 `TraceRegistry` 注册的 Webhook 面板贡献者。
pub(crate) struct WebhookTraceContributor;

#[test]
fn trace_summary_preserves_counts_labels_and_saturated_durations() {
    crate::trace_summary::verify(&WebhookTraceContributor, "Webhooks");
}

impl TraceContributor for WebhookTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(WEBHOOK_PANEL_ID, "debug-panel-webhook", "Webhooks")
                .with_category(TracePanelCategory::Integration)
                .with_order(66)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Operation")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("event_type", "debug-col-event", "Event")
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
        crate::trace_summary::summarize(entries, "Webhooks")
    }
}

pub(crate) fn record_webhook_op(
    op: &'static str,
    event_type: &str,
    status: &'static str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(
            WEBHOOK_PANEL_ID,
            format!("webhook.{op}"),
            event_type.to_owned(),
        )
        .with_duration_us(duration_us)
        .with_severity(if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        })
        .with_field("op", op)
        .with_field("event_type", event_type)
        .with_field("status", status)
    });
}

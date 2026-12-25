//! `DeliveryPlugin` 自报 `delivery` trace 面板：记录热更新/底座/分包发布、吊销与资产上传耗时（脱敏）。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, record_with,
};
use std::time::Instant;

pub(crate) const DELIVERY_PANEL_ID: &str = "delivery";

/// `DeliveryPlugin` 向 `TraceRegistry` 注册的交付控制面面板贡献者。
pub(crate) struct DeliveryTraceContributor;

impl TraceContributor for DeliveryTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(DELIVERY_PANEL_ID, "debug-panel-delivery", "Delivery")
                .with_category(TracePanelCategory::Data)
                .with_order(56)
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
            DELIVERY_PANEL_ID,
            format!("delivery.{op}"),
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
    fn delivery_contributor_summarizes_duration_and_errors() {
        let contributor = DeliveryTraceContributor;
        let entries = vec![
            TraceEntry::new(DELIVERY_PANEL_ID, "delivery.publish_bundle", "app/stable")
                .with_duration_us(150),
            TraceEntry::new(DELIVERY_PANEL_ID, "delivery.publish_pack", "app/beta")
                .with_duration_us(250)
                .with_severity(TraceSeverity::Error),
        ];
        let snap = contributor.summarize(DELIVERY_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.total_duration_us, 400);
        assert_eq!(snap.severity, TraceSeverity::Error);
    }
}

//! `StateMachinePlugin` 自报 `state_machine` trace 面板：记录实例创建、状态转移与耗时（脱敏）。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, record_with,
};
use std::time::Instant;

pub(crate) const STATE_MACHINE_PANEL_ID: &str = "state_machine";

/// `StateMachinePlugin` 向 `TraceRegistry` 注册的状态机面板贡献者。
pub(crate) struct StateMachineTraceContributor;

impl TraceContributor for StateMachineTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(
                STATE_MACHINE_PANEL_ID,
                "debug-panel-state-machine",
                "State Machine",
            )
            .with_category(TracePanelCategory::Data)
            .with_order(55)
            .with_view(TracePanelView::Table)
            .with_columns(vec![
                TraceColumnSpec::new("op", "debug-col-op", "Operation")
                    .with_format(TraceColumnFormat::Badge),
                TraceColumnSpec::new("machine", "debug-col-key", "Machine")
                    .with_format(TraceColumnFormat::Code),
                TraceColumnSpec::new("transition", "debug-col-summary", "Transition")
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
        let mut transitions = 0_usize;
        let mut errors = 0_usize;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.severity == TraceSeverity::Error {
                errors += 1;
            }
            if entry.fields.get("op").and_then(|v| v.as_str()) == Some("fire") {
                transitions += 1;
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
                label_key: "debug-col-summary".into(),
                default_label: "Transitions".into(),
                value: transitions.to_string(),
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
    machine: &str,
    transition: &str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(
            STATE_MACHINE_PANEL_ID,
            format!("state_machine.{op}"),
            format!("{machine}: {transition}"),
        )
        .with_duration_us(duration_us)
        .with_severity(if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        })
        .with_field("op", op)
        .with_field("machine", machine)
        .with_field("transition", transition)
        .with_field("status", if failed { "error" } else { "ok" })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine_contributor_summarizes_ops_and_errors() {
        let contributor = StateMachineTraceContributor;
        let entries = vec![
            TraceEntry::new(
                STATE_MACHINE_PANEL_ID,
                "state_machine.create",
                "order: init",
            )
            .with_duration_us(120)
            .with_field("op", "create"),
            TraceEntry::new(
                STATE_MACHINE_PANEL_ID,
                "state_machine.fire",
                "order: draft->paid",
            )
            .with_duration_us(380)
            .with_severity(TraceSeverity::Error)
            .with_field("op", "fire"),
        ];
        let snap = contributor.summarize(
            STATE_MACHINE_PANEL_ID,
            &entries,
            &TraceThresholds::default(),
        );
        assert_eq!(snap.count, 2);
        assert_eq!(snap.total_duration_us, 500);
        assert_eq!(snap.severity, TraceSeverity::Error);
        assert_eq!(snap.cards[1].value, "1");
    }
}

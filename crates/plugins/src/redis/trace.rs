//! `RedisPlugin` 自报 `redis` trace 面板：统计命令/Lua 脚本调用次数、总耗时与失败高亮。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds,
};
use std::time::Instant;

pub(crate) const REDIS_PANEL_ID: &str = "redis";

/// `RedisPlugin` 向 `TraceRegistry` 注册的 Redis 命令面板贡献者。
pub(crate) struct RedisTraceContributor;

impl TraceContributor for RedisTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(REDIS_PANEL_ID, "debug-panel-redis", "Redis")
                .with_category(TracePanelCategory::Data)
                .with_order(45)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Command")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("key", "debug-col-key", "Key / Script")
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
                default_label: "Commands".into(),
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
pub(crate) fn record_command(op: &str, key: &str, started: Instant, failed: bool) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(REDIS_PANEL_ID, "redis.command", format!("{op} {key}"))
            .with_duration_us(duration_us)
            .with_severity(if failed {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            })
            .with_field("op", op)
            .with_field("key", key)
            .with_field("status", if failed { "error" } else { "ok" })
    });
}

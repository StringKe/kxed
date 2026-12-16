//! `CachePlugin` 自报 `cache` trace 面板：统计 get 命中/未命中率、写入/失效与操作耗时。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds,
};
use std::time::Instant;

pub(crate) const CACHE_PANEL_ID: &str = "cache";

/// `CachePlugin` 向 `TraceRegistry` 注册的缓存面板贡献者。
pub(crate) struct CacheTraceContributor;

impl TraceContributor for CacheTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(CACHE_PANEL_ID, "debug-panel-cache", "Cache")
                .with_category(TracePanelCategory::Data)
                .with_order(40)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Operation")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("key", "debug-col-key", "Key")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("hit", "debug-col-hit", "Result")
                        .with_format(TraceColumnFormat::Status),
                    TraceColumnSpec::new("backend", "debug-col-backend", "Backend")
                        .with_format(TraceColumnFormat::Badge),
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
        let mut hits = 0_usize;
        let mut misses = 0_usize;
        let mut errors = 0_usize;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.severity == TraceSeverity::Error {
                errors += 1;
            }
            match entry.fields.get("hit").and_then(|v| v.as_str()) {
                Some("hit") => hits += 1,
                Some("miss") => misses += 1,
                _ => {}
            }
        }

        let lookups = hits + misses;
        let hit_rate = if lookups > 0 {
            format!("{:.1}%", (hits as f64) * 100.0 / (lookups as f64))
        } else {
            "-".to_owned()
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-op".into(),
                default_label: "Ops".into(),
                value: entries.len().to_string(),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-hit-rate".into(),
                default_label: "Hit Rate".into(),
                value: format!("{hit_rate} ({hits}/{lookups})"),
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
    backend: &'static str,
    key: &str,
    outcome: &'static str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    let sev = if failed {
        TraceSeverity::Error
    } else {
        TraceSeverity::Normal
    };
    record_with(|| {
        TraceEntry::new(CACHE_PANEL_ID, format!("cache.{op}"), key.to_owned())
            .with_duration_us(duration_us)
            .with_severity(sev)
            .with_field("op", op)
            .with_field("key", key)
            .with_field("hit", outcome)
            .with_field("backend", backend)
    });
    if backend == "redis" {
        record_with(|| {
            TraceEntry::new("redis", "redis.command", format!("cache.{op} {key}"))
                .with_duration_us(duration_us)
                .with_severity(sev)
                .with_field("op", format!("CACHE_{}", op.to_ascii_uppercase()))
                .with_field("key", key)
                .with_field("status", outcome)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_contributor_computes_hit_rate() {
        let contributor = CacheTraceContributor;
        let entries = vec![
            TraceEntry::new(CACHE_PANEL_ID, "cache.get", "u:1")
                .with_duration_us(100)
                .with_field("hit", "hit"),
            TraceEntry::new(CACHE_PANEL_ID, "cache.get", "u:2")
                .with_duration_us(200)
                .with_field("hit", "miss"),
        ];
        let snap = contributor.summarize(CACHE_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.cards[1].value, "50.0% (1/2)");
    }
}

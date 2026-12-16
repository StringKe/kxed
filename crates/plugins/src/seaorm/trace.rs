//! `SeaOrmPlugin` 自报 SQL trace 面板：语句模板归一化、dev 可选参数脱敏、耗时、慢查询与 N+1 重复聚合预警。

use kxed_core::debug_trace::redact::{redact_sql_param, redact_sql_template};
use kxed_core::debug_trace::{
    current_session, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TraceGroupSummary, TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot,
    TracePanelView, TraceSeverity, TraceSummaryCard, TraceThresholds, TraceWarning,
};
use sea_orm::metric::Info;
use sea_orm::DbBackend;
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) const SQL_PANEL_ID: &str = "sql";

/// `SeaOrmPlugin` 向 `TraceRegistry` 注册的 SQL 面板贡献者。
pub(crate) struct SeaOrmTraceContributor;

impl TraceContributor for SeaOrmTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(SQL_PANEL_ID, "debug-panel-sql", "SQL")
                .with_category(TracePanelCategory::Data)
                .with_order(20)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("operation", "debug-col-op", "Op")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("sql", "debug-col-sql", "Statement")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("backend", "debug-col-backend", "Backend")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("duration_us", "debug-col-duration", "Duration")
                        .with_format(TraceColumnFormat::Duration),
                    TraceColumnSpec::new("status", "debug-col-status", "Status")
                        .with_format(TraceColumnFormat::Status),
                ]),
        ]
    }

    fn summarize(
        &self,
        _panel_id: &str,
        entries: &[TraceEntry],
        thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let slow_threshold_us = thresholds.slow_sql_ms.saturating_mul(1000);
        let mut total_us = 0_u64;
        let mut slow_count = 0_usize;
        let mut failed_count = 0_usize;
        let mut grouped: BTreeMap<String, (usize, u64, u64)> = BTreeMap::new();

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.duration_us >= slow_threshold_us {
                slow_count += 1;
            }
            if entry.severity == TraceSeverity::Error {
                failed_count += 1;
            }
            let key = entry.group_key.as_deref().unwrap_or(&entry.summary);
            let slot = grouped.entry(key.to_owned()).or_insert((0, 0, 0));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(entry.duration_us);
            slot.2 = slot.2.max(entry.duration_us);
        }

        let mut warnings = Vec::new();
        let mut duplicate_groups = 0_usize;
        let mut groups: Vec<TraceGroupSummary> = grouped
            .into_iter()
            .filter(|(_, (count, _, _))| *count > 1)
            .map(|(key, (count, total_duration_us, max_duration_us))| {
                let is_dup = count >= thresholds.duplicate_sql_threshold;
                if is_dup {
                    duplicate_groups += 1;
                    warnings.push(TraceWarning {
                        code: "n_plus_one".into(),
                        message: format!(
                            "SQL template executed {count} times ({:.2} ms total)",
                            (total_duration_us as f64) / 1000.0
                        ),
                        severity: TraceSeverity::Warn,
                        detail: Some(key.clone()),
                    });
                }
                TraceGroupSummary {
                    key,
                    count,
                    total_duration_us,
                    max_duration_us,
                    severity: if is_dup {
                        TraceSeverity::Warn
                    } else {
                        TraceSeverity::Normal
                    },
                }
            })
            .collect();
        groups.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.total_duration_us.cmp(&a.total_duration_us))
        });

        if slow_count > 0 {
            warnings.push(TraceWarning {
                code: "slow_sql".into(),
                message: format!(
                    "{slow_count} SQL statement(s) exceeded {} ms",
                    thresholds.slow_sql_ms
                ),
                severity: TraceSeverity::Warn,
                detail: None,
            });
        }

        let severity = if failed_count > 0 {
            TraceSeverity::Error
        } else if duplicate_groups > 0 || slow_count > 0 {
            TraceSeverity::Warn
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-card-queries".into(),
                default_label: "Queries".into(),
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
                label_key: "debug-card-slow".into(),
                default_label: "Slow".into(),
                value: slow_count.to_string(),
                severity: if slow_count > 0 {
                    TraceSeverity::Warn
                } else {
                    TraceSeverity::Normal
                },
            },
            TraceSummaryCard {
                label_key: "debug-card-duplicates".into(),
                default_label: "N+1 / Repeated".into(),
                value: duplicate_groups.to_string(),
                severity: if duplicate_groups > 0 {
                    TraceSeverity::Warn
                } else {
                    TraceSeverity::Normal
                },
            },
        ];

        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity,
            cards,
            warnings,
            groups,
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

/// 在 SeaORM metric 回调中向活跃调试会话写入单条 SQL 记录；未开启调试时一次原子检查即返回。
pub(crate) fn record_query(info: &Info<'_>) {
    let Some(session) = current_session() else {
        return;
    };
    let duration_us = u64::try_from(info.elapsed.as_micros()).unwrap_or(u64::MAX);
    let thresholds = session.thresholds();
    let template = redact_sql_template(&info.statement.sql);
    let op = crate::seaorm::pool::query_metrics::kind(&info.statement.sql).to_ascii_uppercase();
    let backend = match info.statement.db_backend {
        DbBackend::Postgres => "postgres",
        DbBackend::MySql => "mysql",
        DbBackend::Sqlite => "sqlite",
        _ => "unknown",
    };
    let severity = if info.failed {
        TraceSeverity::Error
    } else if duration_us >= thresholds.slow_sql_ms.saturating_mul(1000) {
        TraceSeverity::Warn
    } else {
        TraceSeverity::Normal
    };
    let status = if info.failed { "error" } else { "ok" };

    let mut entry = TraceEntry::new(SQL_PANEL_ID, "sql.query", template.clone())
        .with_duration_us(duration_us)
        .with_severity(severity)
        .with_group_key(template.clone())
        .with_field("operation", op)
        .with_field("sql", template)
        .with_field("backend", backend)
        .with_field("status", status)
        .with_field("failed", info.failed);

    if let Some(values) = &info.statement.values {
        entry = entry.with_field("param_count", values.0.len());
        if thresholds.record_sql_params {
            let params: Vec<Value> = values
                .0
                .iter()
                .take(32)
                .map(|val| Value::String(redact_sql_param(None, &format!("{val:?}"))))
                .collect();
            entry = entry.with_field("params", Value::Array(params));
        }
    }

    session.push_entry(entry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_detects_slow_and_n_plus_one_queries() {
        let contributor = SeaOrmTraceContributor;
        let sql = "SELECT * FROM orders WHERE user_id = ?";
        let entries = vec![
            TraceEntry::new(SQL_PANEL_ID, "sql.query", sql)
                .with_duration_us(60_000)
                .with_group_key(sql),
            TraceEntry::new(SQL_PANEL_ID, "sql.query", sql)
                .with_duration_us(12_000)
                .with_group_key(sql),
            TraceEntry::new(SQL_PANEL_ID, "sql.query", sql)
                .with_duration_us(8_000)
                .with_group_key(sql),
        ];
        let snap = contributor.summarize(SQL_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 3);
        assert_eq!(snap.severity, TraceSeverity::Warn);
        assert_eq!(snap.groups.len(), 1);
        assert_eq!(snap.groups[0].count, 3);
        assert!(snap.warnings.iter().any(|w| w.code == "n_plus_one"));
        assert!(snap.warnings.iter().any(|w| w.code == "slow_sql"));
    }
}

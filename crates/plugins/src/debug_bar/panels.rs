//! `DebugBarPlugin` 内建核心面板（Timeline/HTTP 与 Logs）的 `TraceContributor` 实现。

use kxed_core::debug_trace::{
    DebugTraceSnapshot, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TraceLogRecord, TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView,
    TraceSection, TraceSeverity, TraceSummaryCard, TraceThresholds, TraceWarning,
};
use serde_json::json;

/// 内建核心面板贡献者：声明 `timeline` 与 `logs` 两个基础面板。
pub(crate) struct CorePanelsContributor;

impl TraceContributor for CorePanelsContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new("timeline", "debug-panel-timeline", "Timeline")
                .with_category(TracePanelCategory::Core)
                .with_order(10)
                .with_view(TracePanelView::Timeline),
            TracePanelDescriptor::new("logs", "debug-panel-logs", "Logs")
                .with_category(TracePanelCategory::Core)
                .with_order(90)
                .with_view(TracePanelView::Logs)
                .with_columns(vec![
                    TraceColumnSpec::new("level", "debug-col-level", "Level")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("target", "debug-col-target", "Target")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("message", "debug-col-message", "Message"),
                ]),
        ]
    }
}

/// 汇总 Timeline/HTTP 面板：输出响应摘要卡、Top-3 最慢 Span 标注与大 HTML 体积预警。
pub(crate) fn summarize_timeline(
    snapshot: &DebugTraceSnapshot,
    thresholds: &TraceThresholds,
) -> TracePanelSnapshot {
    let mut warnings = Vec::new();
    let mut severity = if snapshot.status >= 500 {
        TraceSeverity::Error
    } else if snapshot.status >= 400 {
        TraceSeverity::Warn
    } else {
        TraceSeverity::Normal
    };

    if snapshot.response_bytes > thresholds.large_html_bytes {
        severity = severity.max(TraceSeverity::Warn);
        warnings.push(TraceWarning {
            code: "large_html".into(),
            message: format!(
                "Response size {} KiB exceeds threshold {} KiB",
                snapshot.response_bytes / 1024,
                thresholds.large_html_bytes / 1024
            ),
            severity: TraceSeverity::Warn,
            detail: Some(snapshot.route.clone()),
        });
    }

    let mut top_spans: Vec<(String, u64)> = snapshot
        .spans
        .iter()
        .map(|s| (s.name.clone(), s.duration_us))
        .collect();
    top_spans.sort_by_key(|a| std::cmp::Reverse(a.1));
    top_spans.truncate(3);

    let cards = vec![
        TraceSummaryCard {
            label_key: "debug-card-status".into(),
            default_label: "Status".into(),
            value: snapshot.status.to_string(),
            severity,
        },
        TraceSummaryCard {
            label_key: "debug-card-duration".into(),
            default_label: "Duration".into(),
            value: format!("{:.2} ms", (snapshot.duration_us as f64) / 1000.0),
            severity: TraceSeverity::Normal,
        },
        TraceSummaryCard {
            label_key: "debug-card-spans".into(),
            default_label: "Spans".into(),
            value: snapshot.spans.len().to_string(),
            severity: TraceSeverity::Normal,
        },
        TraceSummaryCard {
            label_key: "debug-card-bytes".into(),
            default_label: "Response".into(),
            value: format_bytes(snapshot.response_bytes),
            severity: if snapshot.response_bytes > thresholds.large_html_bytes {
                TraceSeverity::Warn
            } else {
                TraceSeverity::Normal
            },
        },
    ];

    let sections = vec![TraceSection {
        title_key: "debug-section-request".into(),
        default_title: "Request".into(),
        items: vec![
            ("method".to_owned(), json!(snapshot.method)),
            ("route".to_owned(), json!(snapshot.route)),
            ("request_id".to_owned(), json!(snapshot.request_id)),
            ("status".to_owned(), json!(snapshot.status)),
            ("response_bytes".to_owned(), json!(snapshot.response_bytes)),
            ("truncated".to_owned(), json!(snapshot.truncated)),
        ],
    }];

    let top_payload = json!({
        "top_spans": top_spans
            .into_iter()
            .map(|(name, duration_us)| json!({ "name": name, "duration_us": duration_us }))
            .collect::<Vec<_>>(),
    });

    TracePanelSnapshot {
        badge: format!("{:.1}ms", (snapshot.duration_us as f64) / 1000.0),
        count: snapshot.spans.len(),
        total_duration_us: snapshot.duration_us,
        severity,
        cards,
        warnings,
        groups: Vec::new(),
        sections,
        entries: Vec::new(),
        payload: Some(top_payload),
    }
}

/// 汇总 Logs 面板：按 ERROR/WARN/INFO 统计并转换为标准 `TraceEntry` 列表。
pub(crate) fn summarize_logs(logs: &[TraceLogRecord]) -> TracePanelSnapshot {
    let mut errors = 0_usize;
    let mut warns = 0_usize;
    let mut entries = Vec::with_capacity(logs.len());

    for log in logs {
        let sev = match log.level.as_str() {
            "ERROR" => {
                errors += 1;
                TraceSeverity::Error
            }
            "WARN" => {
                warns += 1;
                TraceSeverity::Warn
            }
            _ => TraceSeverity::Info,
        };
        let mut entry = TraceEntry::new("logs", log.level.clone(), log.message.clone())
            .with_severity(sev)
            .with_field("level", log.level.clone())
            .with_field("target", log.target.clone())
            .with_field("message", log.message.clone());
        entry.offset_us = log.offset_us;
        for (k, v) in &log.fields {
            entry.fields.insert(k.clone(), v.clone());
        }
        entries.push(entry);
    }

    let severity = if errors > 0 {
        TraceSeverity::Error
    } else if warns > 0 {
        TraceSeverity::Warn
    } else {
        TraceSeverity::Normal
    };

    TracePanelSnapshot {
        badge: logs.len().to_string(),
        count: logs.len(),
        total_duration_us: 0,
        severity,
        cards: vec![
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
            TraceSummaryCard {
                label_key: "debug-card-warns".into(),
                default_label: "Warnings".into(),
                value: warns.to_string(),
                severity: if warns > 0 {
                    TraceSeverity::Warn
                } else {
                    TraceSeverity::Normal
                },
            },
        ],
        warnings: Vec::new(),
        groups: Vec::new(),
        sections: Vec::new(),
        entries,
        payload: None,
    }
}

fn format_bytes(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", (bytes as f64) / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", (bytes as f64) / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

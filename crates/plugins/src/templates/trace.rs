//! `TemplatesPlugin` 自报 `templates` trace 面板：记录服务端模板渲染与错误页替换耗时、体积与失败预警。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, TraceWarning, record_with,
};
use std::time::Instant;

pub(crate) const TEMPLATES_PANEL_ID: &str = "templates";

/// `TemplatesPlugin` 向 `TraceRegistry` 注册的模板渲染诊断面板贡献者。
pub(crate) struct TemplatesTraceContributor;

impl TraceContributor for TemplatesTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(TEMPLATES_PANEL_ID, "debug-panel-templates", "Templates")
                .with_category(TracePanelCategory::Render)
                .with_order(35)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Op")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "Template")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("bytes", "debug-col-bytes", "Bytes")
                        .with_format(TraceColumnFormat::Bytes),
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
        thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let mut total_us = 0_u64;
        let mut max_bytes = 0_usize;
        let mut errors = 0_usize;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if let Some(bytes) = entry.fields.get("bytes").and_then(|v| v.as_u64()) {
                max_bytes = max_bytes.max(bytes as usize);
            }
            if entry.severity >= TraceSeverity::Error {
                errors += 1;
            }
        }

        let mut warnings = Vec::new();
        if errors > 0 {
            warnings.push(TraceWarning {
                code: "templates_render_error".into(),
                message: format!("{errors} template render call(s) failed"),
                severity: TraceSeverity::Error,
                detail: None,
            });
        }
        if max_bytes > thresholds.large_html_bytes {
            warnings.push(TraceWarning {
                code: "templates_large_output".into(),
                message: format!(
                    "Template output {} KiB exceeds threshold {} KiB",
                    max_bytes / 1024,
                    thresholds.large_html_bytes / 1024
                ),
                severity: TraceSeverity::Warn,
                detail: None,
            });
        }

        let severity = if errors > 0 {
            TraceSeverity::Error
        } else if !warnings.is_empty() {
            TraceSeverity::Warn
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-card-duration".into(),
                default_label: "Render Duration".into(),
                value: format!("{:.2} ms", (total_us as f64) / 1000.0),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-bytes".into(),
                default_label: "Max Output".into(),
                value: format!("{} KiB", max_bytes / 1024),
                severity: if max_bytes > thresholds.large_html_bytes {
                    TraceSeverity::Warn
                } else {
                    TraceSeverity::Normal
                },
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
            severity,
            cards,
            warnings,
            groups: Vec::new(),
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_render(
    op: &'static str,
    name: &str,
    namespace: Option<&str>,
    bytes: usize,
    ok: bool,
    started: Instant,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        let mut entry = TraceEntry::new(
            TEMPLATES_PANEL_ID,
            format!("templates.{op}"),
            name.to_owned(),
        )
        .with_duration_us(duration_us)
        .with_severity(if ok {
            TraceSeverity::Normal
        } else {
            TraceSeverity::Error
        })
        .with_field("op", op)
        .with_field("bytes", bytes)
        .with_field("status", if ok { "ok" } else { "error" });
        if let Some(ns) = namespace {
            entry = entry.with_field("namespace", ns);
        }
        entry
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_contributor_flags_errors_and_large_output() {
        let contributor = TemplatesTraceContributor;
        let entries = vec![
            TraceEntry::new(TEMPLATES_PANEL_ID, "templates.render", "home.html")
                .with_duration_us(3_500)
                .with_field("bytes", 512_000_u64),
            TraceEntry::new(TEMPLATES_PANEL_ID, "templates.render", "broken.html")
                .with_severity(TraceSeverity::Error)
                .with_field("status", "error"),
        ];
        let snap = contributor.summarize(TEMPLATES_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.severity, TraceSeverity::Error);
        assert!(
            snap.warnings
                .iter()
                .any(|w| w.code == "templates_render_error")
        );
        assert!(
            snap.warnings
                .iter()
                .any(|w| w.code == "templates_large_output")
        );
    }
}

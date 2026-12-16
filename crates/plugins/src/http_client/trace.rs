//! `HttpClientPlugin` 自报 `http_client` trace 面板：记录出站 HTTP 方法、脱敏目标、状态码、重试次数与耗时。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds,
};
use std::time::Instant;

pub(crate) const HTTP_CLIENT_PANEL_ID: &str = "http_client";

/// `HttpClientPlugin` 向 `TraceRegistry` 注册的出站 HTTP 面板贡献者。
pub(crate) struct HttpClientTraceContributor;

impl TraceContributor for HttpClientTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![TracePanelDescriptor::new(
            HTTP_CLIENT_PANEL_ID,
            "debug-panel-http-client",
            "Outbound HTTP",
        )
        .with_category(TracePanelCategory::Integration)
        .with_order(60)
        .with_view(TracePanelView::Table)
        .with_columns(vec![
            TraceColumnSpec::new("op", "debug-col-op", "Method")
                .with_format(TraceColumnFormat::Badge),
            TraceColumnSpec::new("url", "debug-col-url", "Target")
                .with_format(TraceColumnFormat::Code),
            TraceColumnSpec::new("status", "debug-col-status", "Status")
                .with_format(TraceColumnFormat::Status),
            TraceColumnSpec::new("attempts", "debug-col-type", "Attempts")
                .with_format(TraceColumnFormat::Badge),
            TraceColumnSpec::new("duration_us", "debug-col-duration", "Duration")
                .with_format(TraceColumnFormat::Duration),
        ])]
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
                default_label: "Requests".into(),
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

pub(crate) fn record_request(
    method: &str,
    target: &str,
    status: Result<u16, &str>,
    attempts: u32,
    started: Instant,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        let (status_str, severity) = match status {
            Ok(code) if code >= 500 => (code.to_string(), TraceSeverity::Error),
            Ok(code) if code >= 400 => (code.to_string(), TraceSeverity::Warn),
            Ok(code) => (code.to_string(), TraceSeverity::Normal),
            Err(err) => (err.to_owned(), TraceSeverity::Error),
        };
        TraceEntry::new(
            HTTP_CLIENT_PANEL_ID,
            "http_client.request",
            target.to_owned(),
        )
        .with_duration_us(duration_us)
        .with_severity(severity)
        .with_field("op", method)
        .with_field("url", target)
        .with_field("status", status_str)
        .with_field("attempts", attempts)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_client_contributor_counts_errors() {
        let contributor = HttpClientTraceContributor;
        let entries = vec![
            TraceEntry::new(
                HTTP_CLIENT_PANEL_ID,
                "http_client.request",
                "GET api.example.com/v1/rate",
            )
            .with_duration_us(20_000),
            TraceEntry::new(
                HTTP_CLIENT_PANEL_ID,
                "http_client.request",
                "POST api.example.com/v1/pay",
            )
            .with_duration_us(15_000)
            .with_severity(TraceSeverity::Error),
        ];
        let snap =
            contributor.summarize(HTTP_CLIENT_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.total_duration_us, 35_000);
        assert_eq!(snap.severity, TraceSeverity::Error);
    }
}

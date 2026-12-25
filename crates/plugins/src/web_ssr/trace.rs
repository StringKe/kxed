//! `WebSsrPlugin` 自报 `web_ssr` trace 面板与带 CSP nonce 的 `SsrDocumentHook::BodyEnd` 调试条注入。

use crate::web_ssr::hook::{
    SsrDocumentHook, SsrDocumentHookCtx, SsrDocumentHookSlot, SsrHookOutput,
};
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, TraceWarning, current_injection, record_with,
};
use std::time::Instant;

pub(crate) const WEB_SSR_PANEL_ID: &str = "web_ssr";

/// `WebSsrPlugin` 向 `TraceRegistry` 注册的 SSR 渲染诊断面板贡献者。
pub(crate) struct WebSsrTraceContributor;

impl TraceContributor for WebSsrTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(WEB_SSR_PANEL_ID, "debug-panel-web-ssr", "Web SSR")
                .with_category(TracePanelCategory::Render)
                .with_order(32)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("stage", "debug-col-stage", "Stage")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "URL")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("bytes", "debug-col-bytes", "HTML Bytes")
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
        let mut degraded = false;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if let Some(bytes) = entry.fields.get("bytes").and_then(|v| v.as_u64()) {
                max_bytes = max_bytes.max(bytes as usize);
            }
            if entry
                .fields
                .get("fallback_shell")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                degraded = true;
            }
        }

        let mut warnings = Vec::new();
        if degraded {
            warnings.push(TraceWarning {
                code: "web_ssr_fallback_shell".into(),
                message: "SSR rendered fallback SPA shell instead of full HTML".to_owned(),
                severity: TraceSeverity::Warn,
                detail: None,
            });
        }
        if max_bytes > thresholds.large_html_bytes {
            warnings.push(TraceWarning {
                code: "web_ssr_large_html".into(),
                message: format!(
                    "SSR HTML {} KiB exceeds threshold {} KiB",
                    max_bytes / 1024,
                    thresholds.large_html_bytes / 1024
                ),
                severity: TraceSeverity::Warn,
                detail: None,
            });
        }

        let severity = if !warnings.is_empty() {
            TraceSeverity::Warn
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-card-duration".into(),
                default_label: "SSR Duration".into(),
                value: format!("{:.2} ms", (total_us as f64) / 1000.0),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-bytes".into(),
                default_label: "HTML Size".into(),
                value: format!("{} KiB", max_bytes / 1024),
                severity: if max_bytes > thresholds.large_html_bytes {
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
            groups: Vec::new(),
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

/// 在 `WebSsrPlugin` 的 `BodyEnd` 槽位按需注入调试条占位节点与携带 `csp_nonce` 的同源脚本。
pub(crate) struct WebSsrDebugBarHook;

impl SsrDocumentHook for WebSsrDebugBarHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        SsrDocumentHookSlot::BodyEnd
    }

    fn priority(&self) -> i32 {
        10_000
    }

    fn apply_to_unrendered(&self) -> bool {
        true
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>> {
        let html = current_injection()
            .map(|injection| injection.to_html(ctx.csp_nonce))
            .unwrap_or_default();
        Box::pin(async move { Ok(SsrHookOutput::html(html)) })
    }
}

pub(crate) fn record_render(
    url: &str,
    status: u16,
    html_bytes: usize,
    dehydrated_calls: usize,
    has_nonce: bool,
    started: Instant,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(WEB_SSR_PANEL_ID, "web_ssr.render", url.to_owned())
            .with_duration_us(duration_us)
            .with_field("stage", "render")
            .with_field("bytes", html_bytes)
            .with_field("status", status.to_string())
            .with_field("dehydrated_calls", dehydrated_calls)
            .with_field("csp_nonce", has_nonce)
    });
}

pub(crate) fn record_fallback_shell(url: &str, status: u16, started: Instant) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(WEB_SSR_PANEL_ID, "web_ssr.fallback", url.to_owned())
            .with_duration_us(duration_us)
            .with_severity(TraceSeverity::Warn)
            .with_field("stage", "fallback_shell")
            .with_field("status", status.to_string())
            .with_field("fallback_shell", true)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_ssr_contributor_flags_fallback_and_large_html() {
        let contributor = WebSsrTraceContributor;
        let entries = vec![
            TraceEntry::new(WEB_SSR_PANEL_ID, "web_ssr.render", "/dashboard")
                .with_duration_us(12_000)
                .with_field("bytes", 600_000_u64),
            TraceEntry::new(WEB_SSR_PANEL_ID, "web_ssr.fallback", "/broken")
                .with_severity(TraceSeverity::Warn)
                .with_field("fallback_shell", true),
        ];
        let snap = contributor.summarize(WEB_SSR_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.severity, TraceSeverity::Warn);
        assert!(
            snap.warnings
                .iter()
                .any(|w| w.code == "web_ssr_fallback_shell")
        );
        assert!(snap.warnings.iter().any(|w| w.code == "web_ssr_large_html"));
    }
}

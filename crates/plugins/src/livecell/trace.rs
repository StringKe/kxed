//! `LivecellPlugin` 自报 `livecell` trace 面板与 `DocumentHook::BodyEnd` 调试条按需注入。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, TraceWarning, current_injection,
};
use kxed_livecell::Layout;
use kxed_livecell::hooks::{DocumentHook, RenderHookRegistration, RenderHookRegistry};
use std::sync::Arc;

pub(crate) const LIVECELL_PANEL_ID: &str = "livecell";

/// `LivecellPlugin` 向 `TraceRegistry` 注册的渲染与交互面板贡献者。
pub(crate) struct LivecellTraceContributor;

impl TraceContributor for LivecellTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(LIVECELL_PANEL_ID, "debug-panel-livecell", "Livecell")
                .with_category(TracePanelCategory::Render)
                .with_order(30)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("stage", "debug-col-stage", "Stage")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("channel", "debug-col-channel", "Transport")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "Summary")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("bytes", "debug-col-bytes", "Bytes")
                        .with_format(TraceColumnFormat::Bytes),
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
        let mut morph_fallbacks = 0_usize;
        let mut errors = 0_usize;

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.severity == TraceSeverity::Error {
                errors += 1;
            }
            if let Some(bytes) = entry.fields.get("bytes").and_then(|v| v.as_u64()) {
                max_bytes = max_bytes.max(bytes as usize);
            }
            if entry
                .fields
                .get("fallback")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                morph_fallbacks += 1;
            }
        }

        let mut warnings = Vec::new();
        if max_bytes > thresholds.large_html_bytes {
            warnings.push(TraceWarning {
                code: "livecell_large_html".into(),
                message: format!(
                    "Livecell rendered HTML {} KiB exceeds threshold {} KiB",
                    max_bytes / 1024,
                    thresholds.large_html_bytes / 1024
                ),
                severity: TraceSeverity::Warn,
                detail: None,
            });
        }
        if morph_fallbacks > 0 {
            warnings.push(TraceWarning {
                code: "livecell_morph_fallback".into(),
                message: format!("{morph_fallbacks} diff(s) fell back to full Morph"),
                severity: TraceSeverity::Info,
                detail: None,
            });
        }

        let severity = if errors > 0 {
            TraceSeverity::Error
        } else if max_bytes > thresholds.large_html_bytes {
            TraceSeverity::Warn
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-stage".into(),
                default_label: "Stages".into(),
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
                label_key: "debug-card-bytes".into(),
                default_label: "Max HTML".into(),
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

/// 在 `Layout` 上挂接 `DocumentHook::BodyEnd` 钩子：仅当当前请求处于受权调试作用域时输出占位节点与外链模块脚本。
pub(crate) fn install_document_hook(layout: Layout) -> Layout {
    let mut registry = RenderHookRegistry::new();
    if let Some(existing) = layout.render_hooks() {
        registry.extend(existing);
    }
    registry.add(
        RenderHookRegistration::new(DocumentHook::BodyEnd, |_ctx, sink| {
            if let Some(injection) = current_injection() {
                sink.buf.push_raw(&injection.to_html(None));
            }
        })
        .weight(10_000)
        .id("kxed-debug-bar-body-end"),
    );
    layout.with_render_hooks(Arc::new(registry))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn livecell_contributor_flags_large_html_and_morph_fallback() {
        let contributor = LivecellTraceContributor;
        let entries = vec![
            TraceEntry::new(LIVECELL_PANEL_ID, "livecell.mount", "/admin/employees")
                .with_duration_us(15_000)
                .with_field("stage", "mount")
                .with_field("bytes", 300 * 1024),
            TraceEntry::new(LIVECELL_PANEL_ID, "livecell.diff", "morph fallback")
                .with_field("stage", "diff")
                .with_field("fallback", true),
        ];
        let snap = contributor.summarize(LIVECELL_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.severity, TraceSeverity::Warn);
        assert!(
            snap.warnings
                .iter()
                .any(|w| w.code == "livecell_large_html")
        );
        assert!(
            snap.warnings
                .iter()
                .any(|w| w.code == "livecell_morph_fallback")
        );
    }
}

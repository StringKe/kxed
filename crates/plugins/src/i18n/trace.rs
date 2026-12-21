//! `I18nPlugin` 自报 `i18n` trace 面板：记录请求语言协商结果与缺失翻译键预警。

use kxed_core::debug_trace::{
    record_with, TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSection,
    TraceSeverity, TraceSummaryCard, TraceThresholds, TraceWarning,
};
use serde_json::Value;

pub(crate) const I18N_PANEL_ID: &str = "i18n";

/// `I18nPlugin` 向 `TraceRegistry` 注册的多语言诊断面板贡献者。
pub(crate) struct I18nTraceContributor;

impl TraceContributor for I18nTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(I18N_PANEL_ID, "debug-panel-i18n", "i18n")
                .with_category(TracePanelCategory::Render)
                .with_order(70)
                .with_view(TracePanelView::KeyValue)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Event")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("locale", "debug-col-locale", "Locale")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "Key / Source")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("status", "debug-col-status", "Status")
                        .with_format(TraceColumnFormat::Status),
                ]),
        ]
    }

    fn summarize(
        &self,
        _panel_id: &str,
        entries: &[TraceEntry],
        _thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let mut active_locale = String::new();
        let mut misses = 0_usize;
        let mut items = Vec::new();

        for entry in entries {
            if entry.event_type == "i18n.negotiate" {
                if let Some(loc) = entry.fields.get("locale").and_then(|v| v.as_str()) {
                    active_locale = loc.to_owned();
                }
                items.push(("locale".to_owned(), Value::String(active_locale.clone())));
                items.push(("origin".to_owned(), Value::String(entry.summary.clone())));
                if let Some(cat) = entry.fields.get("catalog").and_then(|v| v.as_str()) {
                    items.push(("catalog".to_owned(), Value::String(cat.to_owned())));
                }
            } else if entry.event_type == "i18n.miss" {
                misses += 1;
            }
        }

        let mut warnings = Vec::new();
        if misses > 0 {
            warnings.push(TraceWarning {
                code: "i18n_missing_key".into(),
                message: format!("{misses} translation key(s) fell back to raw key"),
                severity: TraceSeverity::Warn,
                detail: None,
            });
        }

        let sections = if items.is_empty() {
            Vec::new()
        } else {
            vec![TraceSection {
                title_key: "debug-panel-i18n".into(),
                default_title: "Negotiated Locale".into(),
                items,
            }]
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-locale".into(),
                default_label: "Locale".into(),
                value: if active_locale.is_empty() {
                    "-".to_owned()
                } else {
                    active_locale.clone()
                },
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-warns".into(),
                default_label: "Missing Keys".into(),
                value: misses.to_string(),
                severity: if misses > 0 {
                    TraceSeverity::Warn
                } else {
                    TraceSeverity::Normal
                },
            },
        ];

        TracePanelSnapshot {
            badge: if active_locale.is_empty() {
                entries.len().to_string()
            } else {
                active_locale
            },
            count: entries.len(),
            total_duration_us: 0,
            severity: if misses > 0 {
                TraceSeverity::Warn
            } else {
                TraceSeverity::Normal
            },
            cards,
            warnings,
            groups: Vec::new(),
            sections,
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_negotiate(locale: &str, dir: &str, origin: &str, catalog: Option<&str>) {
    record_with(|| {
        let mut entry = TraceEntry::new(I18N_PANEL_ID, "i18n.negotiate", origin.to_owned())
            .with_field("op", "negotiate")
            .with_field("locale", locale)
            .with_field("dir", dir)
            .with_field("status", "ok");
        if let Some(cat) = catalog {
            entry = entry.with_field("catalog", cat);
        }
        entry
    });
}

pub(crate) fn record_miss(locale: &str, key: &str) {
    record_with(|| {
        TraceEntry::new(I18N_PANEL_ID, "i18n.miss", key.to_owned())
            .with_severity(TraceSeverity::Warn)
            .with_field("op", "miss")
            .with_field("locale", locale)
            .with_field("status", "missing")
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i18n_contributor_reports_missing_keys_as_warning() {
        let contributor = I18nTraceContributor;
        let entries = vec![
            TraceEntry::new(I18N_PANEL_ID, "i18n.negotiate", "cookie")
                .with_field("locale", "zh-CN"),
            TraceEntry::new(I18N_PANEL_ID, "i18n.miss", "orders.unknown_label")
                .with_severity(TraceSeverity::Warn),
        ];
        let snap = contributor.summarize(I18N_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.badge, "zh-CN");
        assert_eq!(snap.severity, TraceSeverity::Warn);
        assert!(snap.warnings.iter().any(|w| w.code == "i18n_missing_key"));
    }
}

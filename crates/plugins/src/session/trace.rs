//! `SessionPlugin` 自报 `session` trace 面板：记录会话存储读写耗时及脱敏后的 Cookie/Guard 摘要。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSection, TraceSeverity,
    TraceSummaryCard, TraceThresholds, record_with,
};
use serde_json::Value;
use std::time::Instant;

pub(crate) const SESSION_PANEL_ID: &str = "session";

/// `SessionPlugin` 向 `TraceRegistry` 注册的会话与 Cookie 面板贡献者。
pub(crate) struct SessionTraceContributor;

impl TraceContributor for SessionTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(SESSION_PANEL_ID, "debug-panel-session", "Session & Cookies")
                .with_category(TracePanelCategory::Security)
                .with_order(50)
                .with_view(TracePanelView::KeyValue)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Operation")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("summary", "debug-col-summary", "Summary")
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
        let mut inbound_cookies = Vec::new();
        let mut outbound_cookies = Vec::new();
        let mut auth_items = Vec::new();

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.severity == TraceSeverity::Error {
                errors += 1;
            }
            match entry.event_type.as_ref() {
                "cookie.inbound" => {
                    let bytes = entry
                        .fields
                        .get("bytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    inbound_cookies.push((
                        entry.summary.clone(),
                        Value::String(format!("[REDACTED] ({bytes} B)")),
                    ));
                }
                "cookie.outbound" => {
                    outbound_cookies.push((
                        entry
                            .fields
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Set-Cookie")
                            .to_owned(),
                        Value::String(entry.summary.clone()),
                    ));
                }
                "auth.guard" => {
                    auth_items.push((
                        entry
                            .fields
                            .get("guard")
                            .and_then(|v| v.as_str())
                            .unwrap_or("guard")
                            .to_owned(),
                        Value::String(entry.summary.clone()),
                    ));
                }
                _ => {}
            }
        }

        let mut sections = Vec::new();
        if !auth_items.is_empty() {
            sections.push(TraceSection {
                title_key: "debug-panel-session".into(),
                default_title: "Identity Guards".into(),
                items: auth_items,
            });
        }
        if !inbound_cookies.is_empty() {
            sections.push(TraceSection {
                title_key: "debug-col-key".into(),
                default_title: "Inbound Cookies (Redacted)".into(),
                items: inbound_cookies,
            });
        }
        if !outbound_cookies.is_empty() {
            sections.push(TraceSection {
                title_key: "debug-col-key".into(),
                default_title: "Outbound Set-Cookie (Redacted)".into(),
                items: outbound_cookies,
            });
        }

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-op".into(),
                default_label: "Events".into(),
                value: entries.len().to_string(),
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
            sections,
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_store_op(op: &'static str, started: Instant, failed: bool) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        TraceEntry::new(
            SESSION_PANEL_ID,
            format!("session.{op}"),
            format!("session {op}"),
        )
        .with_duration_us(duration_us)
        .with_severity(if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        })
        .with_field("op", op)
        .with_field("status", if failed { "error" } else { "ok" })
    });
}

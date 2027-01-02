//! `MailPlugin` 自报 `mail` trace 面板：记录发信通道、耗时、收件人数与成功/失败状态，严格脱敏。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, record_with,
};
use std::time::Instant;

pub(crate) const MAIL_PANEL_ID: &str = "mail";

/// `MailPlugin` 向 `TraceRegistry` 注册的邮件发信面板贡献者。
pub(crate) struct MailTraceContributor;

impl TraceContributor for MailTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(MAIL_PANEL_ID, "debug-panel-mail", "Mail")
                .with_category(TracePanelCategory::Integration)
                .with_order(62)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("op", "debug-col-op", "Operation")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("channel", "debug-col-backend", "Channel")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("template", "debug-col-key", "Template")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("recipients", "debug-col-summary", "Recipients")
                        .with_format(TraceColumnFormat::Text),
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

        let severity = if errors > 0 {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-op".into(),
                default_label: "Sends".into(),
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
                severity,
            },
        ];

        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity,
            cards,
            warnings: Vec::new(),
            groups: Vec::new(),
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_send(
    channel: &'static str,
    template: Option<&str>,
    recipient_count: usize,
    attachment_bytes: usize,
    outcome: &'static str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    let template_label = template.unwrap_or("-").to_owned();
    let summary = format!("{channel} ({recipient_count} rcpt)");
    record_with(|| {
        TraceEntry::new(MAIL_PANEL_ID, "mail.send", summary)
            .with_duration_us(duration_us)
            .with_severity(if failed {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            })
            .with_field("op", "send")
            .with_field("channel", channel)
            .with_field("template", template_label)
            .with_field("recipients", recipient_count)
            .with_field("attachment_bytes", attachment_bytes)
            .with_field("status", outcome)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{MailError, MailFake, MailMessage, Mailer};
    use kxed_core::debug_trace::{DebugTraceLimits, DebugTraceSession, TraceRegistry, scope};
    use std::sync::Arc;

    #[tokio::test]
    async fn mail_contributor_records_redacted_send_attempts() {
        let registry = TraceRegistry::new();
        registry.register(Arc::new(MailTraceContributor));
        assert!(registry.panels().iter().any(|p| p.id == MAIL_PANEL_ID));

        let fake = MailFake::new();
        let mailer = Mailer::fake(&fake);
        let session = Arc::new(DebugTraceSession::new(
            "t1".into(),
            "dev".into(),
            "/_debug".into(),
            "zh-CN".into(),
            "POST".into(),
            "/mail".into(),
            "req-1".into(),
            DebugTraceLimits::default(),
            TraceThresholds::default(),
        ));
        Box::pin(scope(Arc::clone(&session), async {
            mailer
                .send(
                    MailMessage::new()
                        .from("noreply@example.com")
                        .to("hidden-user@example.com")
                        .subject("Secret OTP 123456")
                        .text("Do not expose"),
                )
                .await
                .unwrap();

            fake.fail_next(MailError::Rejected {
                status: Some(550),
                reason: "mailbox unavailable".to_owned(),
            });
            let _ = mailer
                .send(
                    MailMessage::new()
                        .from("noreply@example.com")
                        .to("hidden-user@example.com")
                        .subject("Secret OTP 654321")
                        .text("Do not expose"),
                )
                .await;
        }))
        .await;

        let raw = session
            .snapshot()
            .panels
            .get(MAIL_PANEL_ID)
            .cloned()
            .unwrap_or_default();
        let serialized = serde_json::to_string(&raw).unwrap();
        assert!(
            !serialized.contains("hidden-user@example.com"),
            "{serialized}"
        );
        assert!(!serialized.contains("Secret OTP"), "{serialized}");
        assert!(!serialized.contains("Do not expose"), "{serialized}");

        let snap = registry.summarize_panel(MAIL_PANEL_ID, &raw, &TraceThresholds::default());
        assert_eq!(snap.count, 2);
        assert_eq!(snap.severity, TraceSeverity::Error);
        assert_eq!(snap.cards[2].value, "1");
    }

    #[tokio::test]
    async fn mail_plugin_registers_trace_contributor_in_build_and_publishes_events() {
        use crate::mail::{MailEvent, MailPlugin};
        use kxed_core::ConfigLoader;
        use kxed_core::plugin::PluginManager;
        use kxed_core::testing::EVENT_LIMIT;

        let fake = MailFake::new();
        let plugin = MailPlugin::fake(fake).with_default_from("noreply@example.com");
        let mut rx = plugin.subscribe();

        let config = ConfigLoader::testing().load().unwrap();
        let mut manager = PluginManager::new();
        manager.provide_framework_state(config).unwrap();
        manager
            .provide_framework_state(kxed_core::ProcessTopology::single_process())
            .unwrap();
        manager.register(plugin).unwrap();
        manager.build().unwrap();

        let registry = TraceRegistry::for_state(&manager.app_state()).unwrap();
        assert!(registry.panels().iter().any(|p| p.id == MAIL_PANEL_ID));

        manager.start().await.unwrap();
        let mailer = manager.app_state().require::<Mailer>().unwrap();
        mailer
            .send(
                MailMessage::new()
                    .to("private@example.com")
                    .subject("Secret Code")
                    .text("Body"),
            )
            .await
            .unwrap();

        let event = tokio::time::timeout(EVENT_LIMIT, rx.recv())
            .await
            .expect("mail event")
            .expect("mail event");
        assert!(matches!(event, MailEvent::Sent(e) if e.recipient_count == 1));
        manager.shutdown().await.unwrap();
    }
}

//! `ObjectStorePlugin` 自报 `object_store` trace 面板：记录对象存储操作耗时、后端、脱敏路径摘要与状态。

use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory,
    TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity, TraceSummaryCard,
    TraceThresholds, record_with,
};
use std::time::Instant;

pub(crate) const OBJECT_STORE_PANEL_ID: &str = "object_store";

/// `ObjectStorePlugin` 向 `TraceRegistry` 注册的对象存储面板贡献者。
pub(crate) struct ObjectStoreTraceContributor;

impl TraceContributor for ObjectStoreTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(
                OBJECT_STORE_PANEL_ID,
                "debug-panel-object-store",
                "Object Store",
            )
            .with_category(TracePanelCategory::Data)
            .with_order(48)
            .with_view(TracePanelView::Table)
            .with_columns(vec![
                TraceColumnSpec::new("op", "debug-col-op", "Operation")
                    .with_format(TraceColumnFormat::Badge),
                TraceColumnSpec::new("backend", "debug-col-backend", "Backend")
                    .with_format(TraceColumnFormat::Badge),
                TraceColumnSpec::new("bucket", "debug-col-type", "Bucket")
                    .with_format(TraceColumnFormat::Badge),
                TraceColumnSpec::new("path", "debug-col-key", "Path")
                    .with_format(TraceColumnFormat::Code),
                TraceColumnSpec::new("bytes", "debug-col-size", "Bytes")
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
                default_label: "Ops".into(),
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn record_op(
    op: &'static str,
    backend: &'static str,
    bucket: &str,
    path_summary: &str,
    bytes: Option<u64>,
    outcome: &'static str,
    started: Instant,
    failed: bool,
) {
    let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    record_with(|| {
        let mut entry = TraceEntry::new(
            OBJECT_STORE_PANEL_ID,
            format!("object_store.{op}"),
            path_summary.to_owned(),
        )
        .with_duration_us(duration_us)
        .with_severity(if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        })
        .with_field("op", op)
        .with_field("backend", backend)
        .with_field("bucket", bucket)
        .with_field("path", path_summary)
        .with_field("status", outcome);
        if let Some(bytes) = bytes {
            entry = entry.with_field("bytes", bytes);
        }
        entry
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_store::{ObjectPath, ObjectStoreClient};
    use bytes::Bytes;
    use kxed_core::debug_trace::{DebugTraceLimits, DebugTraceSession, TraceRegistry, scope};
    use std::sync::Arc;

    #[tokio::test]
    async fn object_store_contributor_records_and_summarizes_redacted_ops() {
        let registry = TraceRegistry::new();
        registry.register(Arc::new(ObjectStoreTraceContributor));
        assert!(
            registry
                .panels()
                .iter()
                .any(|p| p.id == OBJECT_STORE_PANEL_ID)
        );

        let client = ObjectStoreClient::memory();
        let session = Arc::new(DebugTraceSession::new(
            "t1".into(),
            "dev".into(),
            "/_debug".into(),
            "zh-CN".into(),
            "POST".into(),
            "/upload".into(),
            "req-1".into(),
            DebugTraceLimits::default(),
            TraceThresholds::default(),
        ));
        let path = ObjectPath::from("docs/secret_user_1/signed_secret.pdf");
        let missing = ObjectPath::from("docs/secret_user_1/missing.pdf");
        scope(Arc::clone(&session), async {
            client.put(&path, Bytes::from_static(b"abc")).await.unwrap();
            let _ = client.get(&path).await.unwrap();
            assert!(client.copy(&missing, &path).await.is_err());
        })
        .await;

        let raw = session
            .snapshot()
            .panels
            .get(OBJECT_STORE_PANEL_ID)
            .cloned()
            .unwrap_or_default();
        let serialized = serde_json::to_string(&raw).unwrap();
        assert!(!serialized.contains("secret_user_1"), "{serialized}");
        assert!(!serialized.contains("signed_secret"), "{serialized}");

        let snap =
            registry.summarize_panel(OBJECT_STORE_PANEL_ID, &raw, &TraceThresholds::default());
        assert_eq!(snap.count, 3);
        assert_eq!(snap.severity, TraceSeverity::Error);
        assert_eq!(snap.cards[2].value, "1");
    }

    #[tokio::test]
    async fn object_store_plugin_registers_trace_in_build_and_publishes_events() {
        use crate::object_store::{ObjectStoreOperation, ObjectStorePlugin};
        use kxed_core::ConfigLoader;
        use kxed_core::plugin::PluginManager;
        use kxed_core::testing::EVENT_LIMIT;

        let plugin = ObjectStorePlugin::memory();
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
        assert!(
            registry
                .panels()
                .iter()
                .any(|p| p.id == OBJECT_STORE_PANEL_ID)
        );

        manager.start().await.unwrap();
        let store = manager.app_state().require::<ObjectStoreClient>().unwrap();
        let path = ObjectPath::from("uploads/token_secret/file.bin");
        let mut writer = store.writer(&path).await.unwrap();
        writer.write(Bytes::from_static(b"123456")).await.unwrap();
        writer.finish().await.unwrap();

        let event = tokio::time::timeout(EVENT_LIMIT, rx.recv())
            .await
            .expect("object store event")
            .expect("object store event");
        assert_eq!(event.operation, ObjectStoreOperation::Put);
        assert_eq!(event.bytes, Some(6));
        assert_eq!(event.outcome, "ok");
        assert!(!event.path_summary.contains("token_secret"));
        manager.shutdown().await.unwrap();
    }
}

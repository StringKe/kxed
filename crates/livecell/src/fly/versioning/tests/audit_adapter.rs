//! `AuditHistoryVersionSource`（`AuditVersionHistory`）适配 `kxed_audit_log` 的测试，以及 Fly 版本管理三语键覆盖校验。

use super::super::{
    ACTION_VERSION_COMPARE_CURRENT, ACTION_VERSION_OPEN_ROLLBACK, ACTION_VERSION_PREVIEW,
    ACTION_VERSION_PUBLISH, AuditHistoryVersionSource, PublishRequest, RollbackRequest,
    VersionActionPermission, VersionFieldValue, VersionHistoryPanel, VersionHistorySource,
    VersionId, VersionStatus,
};
use crate::fly::i18n::{self, EN_FTL, HI_FTL, ZH_CN_FTL};
use crate::fly::ops::{AuditLogFilter, AuditLogRecord, AuditLogSource};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::i18n::message_keys;
use crate::sdui::versioning::FieldDiffKind;
use crate::sdui::{ComponentFuture, LivecellRuntime, Locale, Viewer};
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;

struct StubAuditLog {
    rows: Vec<AuditLogRecord>,
}

impl AuditLogSource for StubAuditLog {
    fn entries(
        &self,
        filter: &AuditLogFilter,
        before: Option<i64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<AuditLogRecord>, ResourceError>> {
        let filter = filter.clone();
        Box::pin(async move {
            let mut matched: Vec<AuditLogRecord> = self
                .rows
                .iter()
                .filter(|row| {
                    (filter.entities.is_empty() || filter.entities.contains(&row.entity))
                        && filter
                            .subject_id
                            .as_ref()
                            .is_none_or(|sub| sub == &row.subject_id)
                        && before.is_none_or(|id| row.id < id)
                })
                .cloned()
                .collect();
            matched.sort_by_key(|a| std::cmp::Reverse(a.id));
            matched.truncate(limit);
            Ok(matched)
        })
    }

    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>> {
        Box::pin(async move { Ok(self.rows.iter().find(|row| row.id == id).cloned()) })
    }
}

fn sample_audit_source() -> AuditHistoryVersionSource {
    let audit = Arc::new(StubAuditLog {
        rows: vec![
            AuditLogRecord {
                id: 101,
                kind: "entity".to_owned(),
                entity: "payment_gateway".to_owned(),
                subject_id: "gw-42".to_owned(),
                tenant_id: Some("acme".to_owned()),
                action: "create".to_owned(),
                changes: json!({
                    "before": {},
                    "after": {
                        "endpoint": "https://pay.old.example",
                        "timeout_ms": 3000,
                        "signing_key": "raw-secret-1"
                    },
                    "redacted": ["signing_key"]
                }),
                actor_type: "admin".to_owned(),
                actor_id: Some("u-1".to_owned()),
                created_at: "2026-12-20T10:00:00Z".to_owned(),
            },
            AuditLogRecord {
                id: 102,
                kind: "entity".to_owned(),
                entity: "payment_gateway".to_owned(),
                subject_id: "gw-42".to_owned(),
                tenant_id: Some("acme".to_owned()),
                action: "update".to_owned(),
                changes: json!({
                    "before": {
                        "endpoint": "https://pay.old.example",
                        "timeout_ms": 3000
                    },
                    "after": {
                        "endpoint": "https://pay.new.example",
                        "timeout_ms": 5000,
                        "signing_key": "raw-secret-2"
                    },
                    "redacted": ["signing_key"],
                    "reason": "切换新支付域名并延长超时"
                }),
                actor_type: "admin".to_owned(),
                actor_id: Some("u-2".to_owned()),
                created_at: "2026-12-21T11:30:00Z".to_owned(),
            },
            // 其他资源的审计日志不得混入 gw-42 的版本历史。
            AuditLogRecord {
                id: 103,
                kind: "entity".to_owned(),
                entity: "payment_gateway".to_owned(),
                subject_id: "gw-other".to_owned(),
                tenant_id: Some("acme".to_owned()),
                action: "update".to_owned(),
                changes: json!({"before": {}, "after": {"endpoint": "https://other.example"}, "redacted": []}),
                actor_type: "admin".to_owned(),
                actor_id: Some("u-9".to_owned()),
                created_at: "2026-12-21T12:00:00Z".to_owned(),
            },
        ],
    });
    AuditHistoryVersionSource::new(audit, "payment_gateway")
        .with_field_label("endpoint", "网关地址")
        .with_field_label("signing_key", "签名密钥")
}

#[tokio::test]
async fn audit_adapter_maps_history_snapshots_and_diffs_with_redaction() {
    let source = sample_audit_source();
    let viewer = Viewer::authenticated("u-1");

    let perms = source.permissions(&viewer, "gw-42").await.unwrap();
    assert!(perms.can_view());
    assert!(perms.can_compare());
    assert!(!perms.can_rollback());
    assert!(!perms.can_publish());

    let page = source
        .list_versions(&viewer, "gw-42", None, 10)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].id, VersionId::new("102"));
    assert_eq!(page.items[0].status, VersionStatus::Current);
    assert_eq!(page.items[0].summary, "切换新支付域名并延长超时");
    assert_eq!(page.items[1].id, VersionId::new("101"));
    assert_eq!(page.items[1].status, VersionStatus::Published);

    // 跨资源访问单条审计记录必须返回 NotFound。
    let cross = source
        .snapshot(&viewer, "gw-42", &VersionId::new("103"))
        .await
        .unwrap_err();
    assert_eq!(cross.kind(), ResourceErrorKind::NotFound);

    // 快照中 redacted 字段必须被彻底屏蔽，连 raw_text JSON 也不得含明文。
    let snap = source
        .snapshot(&viewer, "gw-42", &VersionId::new("101"))
        .await
        .unwrap();
    assert!(snap.is_historical());
    let secret_field = snap
        .fields
        .iter()
        .find(|f| f.key == "signing_key")
        .expect("secret field present");
    assert_eq!(secret_field.value, VersionFieldValue::Redacted);
    assert!(
        !snap
            .raw_text
            .as_deref()
            .unwrap_or("")
            .contains("raw-secret-1")
    );
    assert!(
        snap.raw_text
            .as_deref()
            .unwrap_or("")
            .contains("[REDACTED]")
    );

    // 两个版本对比准确区分变更与脱敏。
    let diff = source
        .diff(
            &viewer,
            "gw-42",
            &VersionId::new("101"),
            &VersionId::new("102"),
        )
        .await
        .unwrap();
    let endpoint = diff.fields.iter().find(|r| r.field == "endpoint").unwrap();
    assert_eq!(endpoint.label, "网关地址");
    assert_eq!(endpoint.kind, FieldDiffKind::Changed);
    assert_eq!(endpoint.before.as_deref(), Some("https://pay.old.example"));
    assert_eq!(endpoint.after.as_deref(), Some("https://pay.new.example"));

    let signing = diff
        .fields
        .iter()
        .find(|r| r.field == "signing_key")
        .unwrap();
    assert_eq!(signing.kind, FieldDiffKind::Redacted);
    assert!(signing.before.is_none() && signing.after.is_none());

    // 审计日志版本源为只读，回滚与发布必须被拒。
    let rollback_err = source
        .rollback(
            &viewer,
            "gw-42",
            RollbackRequest {
                target_version: VersionId::new("101"),
                expected_version: VersionId::new("102"),
                reason: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(rollback_err.kind(), ResourceErrorKind::Denied);

    let publish_err = source
        .publish(
            &viewer,
            "gw-42",
            PublishRequest {
                target_version: VersionId::new("101"),
                expected_version: VersionId::new("102"),
                reason: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(publish_err.kind(), ResourceErrorKind::Denied);
}

#[tokio::test]
async fn audit_adapter_integrates_directly_into_version_history_panel() {
    let source = sample_audit_source().with_permission_resolver(Arc::new(|viewer, _| {
        if viewer.subject() == Some("u-1") {
            Ok(VersionActionPermission::all())
        } else {
            Ok(VersionActionPermission::none())
        }
    }));
    let runtime = LivecellRuntime::default();
    let catalog = i18n::catalog_builder().unwrap().build();
    runtime
        .i18n(
            catalog,
            Locale::en(),
            vec![
                Locale::en(),
                Locale::parse("zh-CN").unwrap(),
                Locale::parse("hi").unwrap(),
            ],
        )
        .unwrap();
    let s = source.clone();
    runtime
        .page("/audit-versions", move || {
            VersionHistoryPanel::new(s.clone(), "gw-42")
        })
        .unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    let mut page = runtime
        .test_localized("/audit-versions", Viewer::authenticated("u-1"), zh)
        .await
        .unwrap();

    // 即使自定义 resolver 给了 all，审计适配器仍强制关闭 rollback/publish 按钮。
    assert!(!page.html().contains(ACTION_VERSION_OPEN_ROLLBACK));
    assert!(!page.html().contains(ACTION_VERSION_PUBLISH));

    page.call(ACTION_VERSION_PREVIEW, [json!("101")])
        .await
        .unwrap();
    assert!(page.html().contains("https://pay.old.example"));
    assert!(!page.html().contains("raw-secret-1"));

    page.call(ACTION_VERSION_COMPARE_CURRENT, [json!("101")])
        .await
        .unwrap();
    assert!(page.html().contains("https://pay.new.example"));
    assert!(!page.html().contains("raw-secret-2"));
}

#[test]
fn versioning_i18n_keys_match_across_en_zh_and_hi() {
    let en_keys: BTreeSet<String> = message_keys(EN_FTL)
        .into_iter()
        .filter(|k| k.starts_with("fly-versioning-"))
        .collect();
    let zh_keys: BTreeSet<String> = message_keys(ZH_CN_FTL)
        .into_iter()
        .filter(|k| k.starts_with("fly-versioning-"))
        .collect();
    let hi_keys: BTreeSet<String> = message_keys(HI_FTL)
        .into_iter()
        .filter(|k| k.starts_with("fly-versioning-"))
        .collect();
    assert!(en_keys.len() >= 20, "expected >= 20 fly-versioning keys");
    assert_eq!(en_keys, zh_keys);
    assert_eq!(en_keys, hi_keys);

    for tag in ["en", "zh-CN", "hi"] {
        let lang = crate::sdui::Language::parse(tag).unwrap();
        assert_ne!(
            i18n::builtin().text(&lang, "fly-versioning-panel-title"),
            "fly-versioning-panel-title"
        );
    }
}

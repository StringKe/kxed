use super::{audit_history_relation, RecordAuditHistoryResource};
use crate::fly::ops::{
    AuditLogExtraColumn, AuditLogFilter, AuditLogPresenter, AuditLogRecord, AuditLogSource,
};
use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation};
use crate::sdui::{ComponentFuture, TableQuery, Viewer};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct FakeAuditSource {
    records: Vec<AuditLogRecord>,
    seen_filters: Arc<Mutex<Vec<AuditLogFilter>>>,
}

impl AuditLogSource for FakeAuditSource {
    fn entries(
        &self,
        filter: &AuditLogFilter,
        before: Option<i64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<AuditLogRecord>, ResourceError>> {
        self.seen_filters.lock().unwrap().push(filter.clone());
        let rows: Vec<AuditLogRecord> = self
            .records
            .iter()
            .filter(|row| {
                if let Some(cursor) = before {
                    if row.id >= cursor {
                        return false;
                    }
                }
                if !filter.entities.is_empty() && !filter.entities.contains(&row.entity) {
                    return false;
                }
                if let Some(subject) = &filter.subject_id {
                    if &row.subject_id != subject {
                        return false;
                    }
                }
                if filter.exclude_kinds.contains(&row.kind) {
                    return false;
                }
                true
            })
            .take(limit)
            .cloned()
            .collect();
        Box::pin(async move { Ok(rows) })
    }

    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>> {
        let found = self.records.iter().find(|r| r.id == id).cloned();
        Box::pin(async move { Ok(found) })
    }
}

fn entry(
    id: i64,
    kind: &str,
    entity: &str,
    subject_id: &str,
    action: &str,
    changes: serde_json::Value,
) -> AuditLogRecord {
    AuditLogRecord {
        id,
        kind: kind.to_owned(),
        entity: entity.to_owned(),
        subject_id: subject_id.to_owned(),
        tenant_id: Some("t1".to_owned()),
        action: action.to_owned(),
        changes,
        actor_type: "employee".to_owned(),
        actor_id: Some("42".to_owned()),
        created_at: format!("2026-12-24T10:00:0{id}Z"),
    }
}

#[tokio::test]
async fn filters_by_subject_id_excludes_authz_decision_and_applies_presenter_labels() {
    let source = Arc::new(FakeAuditSource {
        records: vec![
            entry(
                3,
                "entity",
                "sites",
                "100",
                "update",
                json!({
                    "before": { "status": "draft", "domain": "a.test" },
                    "after": { "status": "published", "domain": "a.test" }
                }),
            ),
            entry(
                2,
                "authz_decision",
                "sites",
                "100",
                "allow",
                json!({ "reason": "ok" }),
            ),
            entry(
                1,
                "record",
                "sites",
                "200",
                "update",
                json!({ "status": "archived" }),
            ),
        ],
        seen_filters: Arc::new(Mutex::new(Vec::new())),
    });

    let presenter = AuditLogPresenter::new()
        .action_label("update", "修改站点")
        .change_key_labels([("status", "状态")])
        .with_actor_resolver(|pairs| async move {
            pairs
                .into_iter()
                .map(|pair| (pair, "张三".to_owned()))
                .collect::<HashMap<_, _>>()
        })
        .with_extra_column(
            AuditLogExtraColumn::text("after.status", "新状态").path("after.status"),
        );

    let resource = RecordAuditHistoryResource::new(source.clone(), ["sites"], "100")
        .with_presenter(presenter.clone());
    let viewer = Viewer::authenticated("1");

    let access = resource.access(&viewer, None).await.unwrap();
    assert!(access.allows(ResourceOperation::List));
    assert!(access.allows(ResourceOperation::View));
    assert!(!access.allows(ResourceOperation::Delete));

    let page = resource.list(&viewer, &TableQuery::new()).await.unwrap();
    assert_eq!(page.len(), 1);
    let row = page.records()[0].value();
    assert_eq!(row["id"], json!("3"));
    assert_eq!(row["action_label"], json!("修改站点"));
    assert_eq!(row["actor_label"], json!("张三"));
    assert_eq!(row["changes_summary"], json!("状态: draft -> published"));
    assert_eq!(row["extras"]["after.status"], json!("published"));

    {
        let filters = source.seen_filters.lock().unwrap();
        assert_eq!(filters.len(), 1);
        assert_eq!(filters[0].subject_id.as_deref(), Some("100"));
        assert_eq!(filters[0].entities, vec!["sites".to_owned()]);
        assert!(filters[0]
            .exclude_kinds
            .contains(&"authz_decision".to_owned()));
    }

    // 另一条记录的审计条目不允许通过当前子表 find 越权读取
    let err = resource.find(&viewer, &"1".to_owned()).await.unwrap_err();
    assert_eq!(err.kind(), ResourceErrorKind::NotFound);

    // 便捷构造器返回带稳定 slug 的 EmbeddedRelation
    let relation = audit_history_relation::<i64>(source, ["sites"], Some(presenter));
    assert_eq!(relation.slug(), "audit-history");
}

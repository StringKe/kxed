//! 只读操作审计日志页的 procedure：直接读框架已有 `kxed_audit_log` 表（经 `AuditLogSource`），支持按 `kind`、`entity`、`actor_id` 筛选与游标分页，详情页附漂亮格式化 JSON 与脱敏字段摘要。

use super::operator::{app_err, require_operator};
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{AuditLogFilter, AuditLogPresenter, AuditLogRecord, AuditLogSource};
use kxed_runtime::procedure::{query, FilterValue, ListInput};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct Target {
    #[garde(skip)]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(crate) struct AuditLogView {
    id: String,
    created_at: String,
    kind: String,
    entity: String,
    entity_label: Option<String>,
    subject_id: String,
    subject_label: String,
    tenant_id: Option<String>,
    action: String,
    action_label: Option<String>,
    actor_type: String,
    actor_id: Option<String>,
    actor: String,
    actor_label: String,
    changes: Value,
    changes_pretty: String,
    redacted_fields: Vec<String>,
    redacted_summary: Option<String>,
}

/// 列表与详情都只给运维；审计日志严格只读，没有新建、编辑与删除。
#[query(name = "ops.audit_log.access")]
pub(super) async fn access(ctx: &AppCtx, input: Target) -> Result<Vec<String>, AppErr> {
    match super::operator::allows(ctx).await? {
        true if input.id.is_none() => Ok(vec!["list".to_owned()]),
        true => Ok(vec!["view".to_owned()]),
        false => Ok(Vec::new()),
    }
}

/// 游标是上一页最后一条的 id（降序），多取一条判断还有没有下一页。
#[query(name = "ops.audit_log.list")]
pub(super) async fn list(
    ctx: &AppCtx,
    input: ListInput,
) -> Result<Collection<AuditLogView>, AppErr> {
    require_operator(ctx).await?;
    let before = input
        .after
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<i64>()
                .map_err(|_| AppErr::unprocessable("the audit log cursor is not a number"))
        })
        .transpose()?;
    let raw_kind = filter_text(&input, "kind");
    let (kind, exclude_kinds) = match raw_kind.as_deref() {
        None | Some("operations") => (None, vec!["authz_decision".to_owned()]),
        Some("all") => (None, Vec::new()),
        Some(specific) => (Some(specific.to_owned()), Vec::new()),
    };
    let filter = AuditLogFilter {
        kind,
        exclude_kinds,
        entity: filter_text(&input, "entity"),
        actor_id: filter_text(&input, "actor_id"),
    };
    let limit = input.per_page_within(100) as usize;
    let mut rows = source(ctx)?
        .entries(&filter, before, limit + 1)
        .await
        .map_err(app_err)?;
    let has_more = rows.len() > limit;
    let next_cursor = has_more.then(|| {
        rows.truncate(limit);
        rows.last().map(|row| row.id.to_string())
    });
    let actor_names = resolve_actor_names(ctx, &rows).await;
    let presenter = ctx.state::<AuditLogPresenter>();
    let subject_names = resolve_subject_names(presenter.as_deref(), &rows).await;
    Ok(Collection {
        data: rows
            .iter()
            .map(|row| view_with_names(row, &actor_names, presenter.as_deref(), &subject_names))
            .collect(),
        meta: PageMeta::Cursor {
            limit: limit as u64,
            next_cursor: next_cursor.flatten(),
            has_more,
        },
        links: PageLinks::default(),
    })
}

#[query(name = "ops.audit_log.find")]
pub(super) async fn find(ctx: &AppCtx, input: Target) -> Result<AuditLogView, AppErr> {
    require_operator(ctx).await?;
    let id = input
        .id
        .ok_or_else(|| AppErr::unprocessable("the audit log procedure needs an id"))?
        .parse::<i64>()
        .map_err(|_| AppErr::not_found())?;
    let row = source(ctx)?
        .entry(id)
        .await
        .map_err(app_err)?
        .ok_or_else(AppErr::not_found)?;
    let actor_names = resolve_actor_names(ctx, std::slice::from_ref(&row)).await;
    let presenter = ctx.state::<AuditLogPresenter>();
    let subject_names =
        resolve_subject_names(presenter.as_deref(), std::slice::from_ref(&row)).await;
    Ok(view_with_names(
        &row,
        &actor_names,
        presenter.as_deref(),
        &subject_names,
    ))
}

fn source(ctx: &AppCtx) -> Result<Arc<dyn AuditLogSource>, AppErr> {
    let state = ctx
        .state::<Arc<dyn AuditLogSource>>()
        .ok_or_else(|| AppErr::internal("the audit log source is not registered"))?;
    Ok((*state).clone())
}

fn filter_text(input: &ListInput, key: &str) -> Option<String> {
    match input.filters.get(key) {
        Some(FilterValue::Text(value)) => {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Some(FilterValue::Many(values)) => values
            .first()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        _ => None,
    }
}

pub(crate) async fn resolve_actor_names(
    ctx: &AppCtx,
    rows: &[AuditLogRecord],
) -> HashMap<i64, String> {
    let mut names = HashMap::new();
    #[cfg(feature = "livecell-fly")]
    {
        let Some(accounts) = ctx.state::<crate::livecell::fly::FlyAccounts>() else {
            return names;
        };
        let Ok(admin) = accounts.admin() else {
            return names;
        };
        let ids: BTreeSet<i64> = rows
            .iter()
            .filter(|row| row.actor_type != "system")
            .filter_map(|row| {
                row.actor_id
                    .as_deref()
                    .and_then(kxed_livecell::fly::account::account_id)
            })
            .collect();
        for id in ids {
            if let Ok(Some(record)) = admin.find_by_id(id).await {
                let label = if !record.display_name.trim().is_empty() {
                    record.display_name
                } else {
                    record.identifier
                };
                if !label.trim().is_empty() {
                    names.insert(id, label);
                }
            }
        }
    }
    #[cfg(not(feature = "livecell-fly"))]
    let _ = (ctx, rows);
    names
}

async fn resolve_subject_names(
    presenter: Option<&AuditLogPresenter>,
    rows: &[AuditLogRecord],
) -> HashMap<(String, String), String> {
    let Some(presenter) = presenter else {
        return HashMap::new();
    };
    let pairs: BTreeSet<(String, String)> = rows
        .iter()
        .filter(|row| !row.subject_id.trim().is_empty())
        .map(|row| (row.entity.clone(), row.subject_id.clone()))
        .collect();
    if pairs.is_empty() {
        return HashMap::new();
    }
    presenter.resolve_subjects(pairs.into_iter().collect()).await
}

#[cfg(test)]
pub(crate) fn view(record: &AuditLogRecord) -> AuditLogView {
    view_with_names(record, &HashMap::new(), None, &HashMap::new())
}

pub(crate) fn view_with_names(
    record: &AuditLogRecord,
    actor_names: &HashMap<i64, String>,
    presenter: Option<&AuditLogPresenter>,
    subject_names: &HashMap<(String, String), String>,
) -> AuditLogView {
    let actor = match record.actor_id.as_deref() {
        Some(id) if !id.is_empty() => format!("{}:{id}", record.actor_type),
        _ => record.actor_type.clone(),
    };
    let actor_label = if record.actor_type == "system" {
        "system".to_owned()
    } else if let Some(resolved) = record
        .actor_id
        .as_deref()
        .and_then(|raw| raw.parse::<i64>().ok())
        .and_then(|id| actor_names.get(&id))
    {
        resolved.clone()
    } else {
        actor.clone()
    };
    let entity_label = presenter
        .and_then(|p| p.entity_display(&record.entity))
        .map(str::to_owned);
    let action_label = presenter
        .and_then(|p| p.action_display(&record.action))
        .map(str::to_owned);
    let subject_label = subject_names
        .get(&(record.entity.clone(), record.subject_id.clone()))
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| record.subject_id.clone());
    let redacted_fields = redacted_fields(&record.changes);
    let redacted_summary = (!redacted_fields.is_empty()).then(|| redacted_fields.join(", "));
    let changes_pretty = serde_json::to_string_pretty(&record.changes)
        .unwrap_or_else(|_| record.changes.to_string());
    AuditLogView {
        id: record.id.to_string(),
        created_at: record.created_at.clone(),
        kind: record.kind.clone(),
        entity: record.entity.clone(),
        entity_label,
        subject_id: record.subject_id.clone(),
        subject_label,
        tenant_id: record.tenant_id.clone(),
        action: record.action.clone(),
        action_label,
        actor_type: record.actor_type.clone(),
        actor_id: record.actor_id.clone(),
        actor,
        actor_label,
        changes: record.changes.clone(),
        changes_pretty,
        redacted_fields,
        redacted_summary,
    }
}

fn redacted_fields(changes: &Value) -> Vec<String> {
    changes
        .get("redacted")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn sample_record(id: i64, entity: &str, subject_id: &str) -> AuditLogRecord {
        AuditLogRecord {
            id,
            kind: "authz_change".to_owned(),
            entity: entity.to_owned(),
            subject_id: subject_id.to_owned(),
            tenant_id: Some("default".to_owned()),
            action: "edge_granted".to_owned(),
            changes: Value::Null,
            actor_type: "user".to_owned(),
            actor_id: Some("23".to_owned()),
            created_at: "2026-12-09T16:26:05.142Z".to_owned(),
        }
    }

    #[tokio::test]
    async fn presenter_resolves_entity_and_subject_labels_in_single_deduplicated_batch() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let presenter = AuditLogPresenter::new()
            .entity_label("Employee", "员工")
            .entity_label("Group", "权限组")
            .action_label("edge_granted", "授权生效")
            .action_labels([("force_logout", "强制下线")])
            .with_subject_resolver(move |pairs| {
                let calls_ref = Arc::clone(&calls_ref);
                async move {
                    calls_ref.fetch_add(1, Ordering::SeqCst);
                    let mut out = HashMap::new();
                    for (entity, subject_id) in pairs {
                        match (entity.as_str(), subject_id.as_str()) {
                            ("Employee", "Employee::\"5\"") => {
                                out.insert((entity, subject_id), "张三".to_owned());
                            }
                            ("Group", "Group::\"media_ops\"") => {
                                out.insert((entity, subject_id), "媒体运营组".to_owned());
                            }
                            _ => {}
                        }
                    }
                    out
                }
            });

        let rows = vec![
            sample_record(1, "Employee", "Employee::\"5\""),
            sample_record(2, "Employee", "Employee::\"5\""),
            sample_record(3, "Group", "Group::\"media_ops\""),
            sample_record(4, "Group", "Group::\"unknown\""),
        ];
        let subject_names = resolve_subject_names(Some(&presenter), &rows).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let v1 = view_with_names(&rows[0], &HashMap::new(), Some(&presenter), &subject_names);
        assert_eq!(v1.entity, "Employee");
        assert_eq!(v1.entity_label.as_deref(), Some("员工"));
        assert_eq!(v1.action, "edge_granted");
        assert_eq!(v1.action_label.as_deref(), Some("授权生效"));
        assert_eq!(v1.subject_id, "Employee::\"5\"");
        assert_eq!(v1.subject_label, "张三");

        let v3 = view_with_names(&rows[2], &HashMap::new(), Some(&presenter), &subject_names);
        assert_eq!(v3.entity_label.as_deref(), Some("权限组"));
        assert_eq!(v3.subject_label, "媒体运营组");

        let v4 = view_with_names(&rows[3], &HashMap::new(), Some(&presenter), &subject_names);
        assert_eq!(v4.subject_label, "Group::\"unknown\"");
    }
}

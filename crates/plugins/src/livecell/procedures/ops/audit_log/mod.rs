//! 只读操作审计日志页的 procedure：直接读框架已有 `kxed_audit_log` 表（经 `AuditLogSource`），支持按 `kind`、`entity`、`subject_id`、`actor_id` 与日期区间筛选、游标分页，详情页附漂亮格式化 JSON 与脱敏字段摘要。

use super::operator::{app_err, require_operator};
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{
    audit_entity_candidates, AuditActorMatch, AuditLogFilter, AuditLogPresenter, AuditLogRecord,
    AuditLogSource,
};
use kxed_livecell::fly::{UtcRange, ViewerTimezone};
use kxed_livecell::{Language, LivecellRuntime};
use kxed_runtime::procedure::{query, FilterValue, ListInput};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

const DEFAULT_AUDIT_LOG_PER_PAGE: u32 = 25;
const MAX_AUDIT_LOG_PER_PAGE: u32 = 100;

pub(super) fn effective_per_page(per_page: Option<u32>) -> usize {
    per_page
        .unwrap_or(DEFAULT_AUDIT_LOG_PER_PAGE)
        .clamp(1, MAX_AUDIT_LOG_PER_PAGE) as usize
}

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
    let presenter = ctx.state::<AuditLogPresenter>();
    let filter = AuditLogFilter {
        kind,
        exclude_kinds,
        entities: filter_text(&input, "entity")
            .map(|text| audit_entity_candidates(&text, presenter.as_deref(), &languages(ctx)))
            .unwrap_or_default(),
        subject_id: filter_text(&input, "subject_id"),
        actors: filter_text(&input, "actor_id")
            .map(|text| AuditActorMatch::candidates(&text))
            .unwrap_or_default(),
        created_from: day_bound(&input, "created_at_from", |range| range.start_iso())?,
        created_to: day_bound(&input, "created_at_to", |range| range.end_iso())?,
    };
    let limit = effective_per_page(input.per_page);
    let mut rows = source(ctx)?
        .entries(&filter, before, limit + 1)
        .await
        .map_err(app_err)?;
    let has_more = rows.len() > limit;
    let next_cursor = has_more.then(|| {
        rows.truncate(limit);
        rows.last().map(|row| row.id.to_string())
    });
    let (actor_names, subject_names) = tokio::join!(
        resolve_actor_names(ctx, &rows),
        resolve_subject_names(presenter.as_deref(), &rows),
    );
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
    let presenter = ctx.state::<AuditLogPresenter>();
    let (actor_names, subject_names) = tokio::join!(
        resolve_actor_names(ctx, std::slice::from_ref(&row)),
        resolve_subject_names(presenter.as_deref(), std::slice::from_ref(&row)),
    );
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

/// 日期区间筛选器传来 `YYYY-MM-DD`，按页面的 viewer 时区换算成当天的 UTC 半开区间边界；与 Fly SeaORM 列表的下推规则一致。
fn day_bound(
    input: &ListInput,
    key: &str,
    pick: impl FnOnce(&UtcRange) -> String,
) -> Result<Option<String>, AppErr> {
    filter_text(input, key)
        .map(|date| {
            ViewerTimezone::current()
                .day_utc_range(&date)
                .map(|range| pick(&range))
                .map_err(|_| AppErr::unprocessable("the audit log date filter is not YYYY-MM-DD"))
        })
        .transpose()
}

/// procedure 不知道 viewer 的语言，所以对象展示名按每种可协商语言都比一次，文案与页面同一份目录。
fn languages(ctx: &AppCtx) -> Vec<Language> {
    ctx.state::<LivecellRuntime>()
        .map(|runtime| {
            runtime
                .supported_locales()
                .into_iter()
                .map(|locale| runtime.language(locale))
                .collect()
        })
        .unwrap_or_default()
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
        let Some(admin) = accounts.admin_if_supported() else {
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
        let lookups = futures_util::future::join_all(ids.into_iter().map(|id| {
            let admin = &admin;
            async move { (id, admin.find_by_id(id).await) }
        }))
        .await;
        for (id, result) in lookups {
            if let Ok(Some(record)) = result {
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
    presenter
        .resolve_subjects(pairs.into_iter().collect())
        .await
}

#[cfg(all(test, feature = "livecell-fly-seaorm"))]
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
mod tests;

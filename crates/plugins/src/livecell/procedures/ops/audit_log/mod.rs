//! 只读操作审计日志页的 procedure：直接读框架已有 `kxed_audit_log` 表（经 `AuditLogSource`），支持按 `kind`、`entity`、`subject_id`、`actor_id` 与日期区间筛选、游标分页，详情页附漂亮格式化 JSON 与脱敏字段摘要。

mod view;

use super::operator::{app_err, require_operator};
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{
    audit_entity_candidates, AuditActorMatch, AuditLogFilter, AuditLogPresenter, AuditLogRecord,
    AuditLogSort, AuditLogSortColumn, AuditLogSource,
};
use kxed_livecell::fly::{UtcRange, ViewerTimezone};
use kxed_livecell::{Language, LivecellRuntime};
use kxed_runtime::procedure::{query, FilterValue, ListInput, SortKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
#[cfg(all(test, feature = "livecell-fly-seaorm"))]
pub(crate) use view::view;
pub(crate) use view::{view_with_names, AuditLogView, ResolvedActors};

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

/// 列表与详情都只给运维；审计日志严格只读，没有新建、编辑与删除。
#[query(name = "ops.audit_log.access")]
pub(super) async fn access(ctx: &AppCtx, input: Target) -> Result<Vec<String>, AppErr> {
    match super::operator::allows(ctx).await? {
        true if input.id.is_none() => Ok(vec!["list".to_owned()]),
        true => Ok(vec!["view".to_owned()]),
        false => Ok(Vec::new()),
    }
}

/// 游标按排序列生成（`created_at` 用 `<rfc3339>|<id>`，`id` 用 `<id>`），多取一条判断还有没有下一页。
#[query(name = "ops.audit_log.list")]
pub(crate) async fn list(
    ctx: &AppCtx,
    input: ListInput,
) -> Result<Collection<AuditLogView>, AppErr> {
    require_operator(ctx).await?;
    let sort = parse_sort(&input.sort)?;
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
        request_id: filter_text(&input, "request_id"),
        created_from: day_bound(&input, "created_at_from", |range| range.start_iso())?,
        created_to: day_bound(&input, "created_at_to", |range| range.end_iso())?,
    };
    let limit = effective_per_page(input.per_page);
    let mut rows = source(ctx)?
        .entries_sorted(&filter, Some(sort), input.after.as_deref(), limit + 1)
        .await
        .map_err(app_err)?;
    let has_more = rows.len() > limit;
    let next_cursor = has_more.then(|| {
        rows.truncate(limit);
        rows.last().map(|row| encode_cursor(sort.column, row))
    });
    let (actor_names, subject_names) = tokio::join!(
        resolve_actor_names(ctx, presenter.as_deref(), &rows),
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

fn parse_sort(keys: &[SortKey]) -> Result<AuditLogSort, AppErr> {
    if keys.is_empty() {
        return Ok(AuditLogSort::default());
    }
    let mut resolved = None;
    for key in keys {
        let column = match key.column.as_str() {
            "created_at" => AuditLogSortColumn::CreatedAt,
            "id" => AuditLogSortColumn::Id,
            other => {
                return Err(AppErr::unprocessable(format!(
                    "the audit log cannot be sorted by `{other}`"
                )));
            }
        };
        if resolved.is_none() {
            resolved = Some(AuditLogSort::new(column, key.direction));
        }
    }
    Ok(resolved.unwrap_or_default())
}

fn encode_cursor(column: AuditLogSortColumn, row: &AuditLogRecord) -> String {
    match column {
        AuditLogSortColumn::CreatedAt => format!("{}|{}", row.created_at, row.id),
        AuditLogSortColumn::Id => row.id.to_string(),
    }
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
        resolve_actor_names(ctx, presenter.as_deref(), std::slice::from_ref(&row)),
        resolve_subject_names(presenter.as_deref(), std::slice::from_ref(&row)),
    );
    Ok(view_with_names(
        &row,
        &actor_names,
        presenter.as_deref(),
        &subject_names,
    ))
}

/// 与 `FlyPanels::audit_log()` 同口径解析审计源：显式 `AuditLogSource` 优先，缺省时按 `AuditLogStore` 与数据库连接回退。
fn source(ctx: &AppCtx) -> Result<Arc<dyn AuditLogSource>, AppErr> {
    if let Some(state) = ctx.state::<Arc<dyn AuditLogSource>>() {
        return Ok((*state).clone());
    }
    #[cfg(feature = "livecell-fly-seaorm")]
    {
        use crate::livecell::fly::SeaOrmAuditLog;
        use crate::seaorm::audit::history::{AuditLogStore, AuditTables};
        use crate::seaorm::sea_orm::DatabaseConnection;

        if let Some(store) = ctx.state::<Arc<dyn AuditLogStore>>() {
            return Ok(Arc::new(SeaOrmAuditLog::with_store((*store).clone())));
        }
        if let Some(conn) = ctx.state::<DatabaseConnection>() {
            let source = match ctx.state::<AuditTables>() {
                Some(tables) => SeaOrmAuditLog::with_tables((*conn).clone(), (*tables).clone()),
                None => SeaOrmAuditLog::new((*conn).clone()),
            };
            return Ok(Arc::new(source));
        }
    }
    Err(AppErr::internal("the audit log source is not registered"))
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
    presenter: Option<&AuditLogPresenter>,
    rows: &[AuditLogRecord],
) -> ResolvedActors {
    let mut resolved = ResolvedActors::default();
    if let Some(presenter) = presenter {
        let pairs: BTreeSet<(String, String)> = rows
            .iter()
            .filter(|row| row.actor_type != "system")
            .filter_map(|row| {
                let actor_id = row.actor_id.as_deref()?.trim();
                (!actor_id.is_empty()).then(|| (row.actor_type.clone(), actor_id.to_owned()))
            })
            .collect();
        if !pairs.is_empty() {
            resolved.by_pair = presenter
                .resolve_actors(pairs.into_iter().collect())
                .await;
        }
    }
    #[cfg(feature = "livecell-fly")]
    {
        let Some(accounts) = ctx.state::<crate::livecell::fly::FlyAccounts>() else {
            return resolved;
        };
        let Some(admin) = accounts.admin_if_supported() else {
            return resolved;
        };
        let ids: BTreeSet<i64> = rows
            .iter()
            .filter(|row| row.actor_type != "system")
            .filter(|row| {
                row.actor_id.as_deref().is_none_or(|actor_id| {
                    !resolved
                        .by_pair
                        .contains_key(&(row.actor_type.clone(), actor_id.to_owned()))
                })
            })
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
                    resolved.by_id.insert(id, label);
                }
            }
        }
    }
    #[cfg(not(feature = "livecell-fly"))]
    let _ = (ctx, rows);
    resolved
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

#[cfg(test)]
mod tests;

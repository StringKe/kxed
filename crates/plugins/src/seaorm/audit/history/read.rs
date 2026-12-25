use super::diff::{tuple_key, value_text};
pub use super::payload_filter::AuditPayloadFilter;
use super::payload_filter::apply_payload_filter;
use super::{AuditTables, KIND_ENTITY, row, search};
use crate::seaorm::AsConnection;
use crate::seaorm::audit::{Audited, DateTimeUtc};
use crate::seaorm::tenant::{TenantScoped, tenant_value};
use kxed_core::{AppErr, TenantSource};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, IntoValueTuple, Order, Query};
use sea_orm::{ConnectionTrait, DbErr, FromQueryResult, PrimaryKeyTrait};

/// 审计日志表的一行。实体变更的 `changes` 是 `{"before": {..}, "after": {..}, "redacted": [..]}`：update 只含变化的业务列，删除的 `before` 是删除前的整行业务列，`#[audit(redact)]` 的列只在 `redacted` 里出现列名；`audit::record` 的行是写入时的 payload。
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AuditLogEntry {
    pub id: i64,
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    /// 带 `#[tenant]` 的实体是行所属租户的文本，其余为 `None`。
    pub tenant_id: Option<String>,
    pub action: String,
    pub changes: serde_json::Value,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub created_at: DateTimeUtc,
}

/// 审计日志查询排序方式；均命中 `(created_at, id)` 联合索引或 `PRIMARY KEY (id)`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditLogOrder {
    CreatedAtDesc,
    CreatedAtAsc,
    IdDesc,
    IdAsc,
}

/// 审计日志游标边界，与 [`AuditLogOrder`] 一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditLogCursor {
    CreatedAt { created_at: DateTimeUtc, id: i64 },
    Id(i64),
}

/// 审计日志按条件查询参数，供 [`super::AuditLogStore::query`] 与 SQL 底层查询共用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditLogQuery {
    pub kind: Option<String>,
    pub exclude_kinds: Vec<String>,
    /// 命中其中任一 `subject`；空表示不限。
    pub subjects: Vec<String>,
    /// 排除这些 `subject`；空表示不排除。
    pub exclude_subjects: Vec<String>,
    pub subject_id: Option<String>,
    /// 命中其中任一 `action`；空表示不限。
    pub actions: Vec<String>,
    /// 文本搜索：`subject` 含该文本（大小写按数据库 LIKE 规则），或 `subject_id` 与它完全相等；`%`、`_` 按字面匹配。
    pub search: Option<String>,
    pub tenant_id: Option<String>,
    /// 命中其中任一操作者；空表示不限。
    pub actors: Vec<AuditLogActor>,
    /// 按 `changes.request_id` 精确筛选；为空表示不限。
    pub request_id: Option<String>,
    /// 按 `changes` JSON 载荷字段下推筛选条件；多项之间为逻辑与。
    pub payload_filters: Vec<AuditPayloadFilter>,
    /// `created_at` 下界（含）。
    pub created_from: Option<DateTimeUtc>,
    /// `created_at` 上界（不含），与 `created_from` 组成半开区间。
    pub created_to: Option<DateTimeUtc>,
    pub before_id: Option<i64>,
    pub limit: Option<u64>,
    /// 为 `true` 时按 `created_at DESC, id DESC` 排序；否则按 `id DESC` 排序。
    pub order_by_created_at_desc: bool,
    /// 显式排序方式；设置时优先于 `order_by_created_at_desc`。
    pub order: Option<AuditLogOrder>,
    /// 显式游标边界；设置时优先于 `before_id`。
    pub cursor: Option<AuditLogCursor>,
}

/// [`AuditLogQuery::actors`] 的一项：`actor_type` 为 `None` 时只按 `actor_id` 匹配。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditLogActor {
    pub actor_type: Option<String>,
    pub actor_id: String,
}

/// 只由不带 `#[tenant]` 的 `#[audit(history)]` 实体实现，[`history`] 据此在类型检查时拒绝其余实体。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no change history readable without a tenant",
    label = "audit::history reads #[audit(history)] entities without #[tenant]",
    note = "add `history` to the #[audit(..)] attribute; a #[tenant] entity reads its history with audit::history_in(&ctx, db, id)"
)]
pub trait Recorded: Audited {}

/// 只由带 `#[tenant]` 的 `#[audit(history)]` 实体实现，[`history_in`] 据此在类型检查时拒绝其余实体。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no tenant-scoped change history",
    label = "audit::history_in reads #[tenant] entities declared with #[audit(history)]",
    note = "add `history` to the #[audit(..)] attribute; an entity without #[tenant] reads its history with audit::history(db, id)"
)]
pub trait TenantRecorded: Audited + TenantScoped {}

/// 查询不带 `#[tenant]` 的 `#[audit(history)]` 实体主键 `id` 的变更记录（按时间倒序）；其他实体在编译期拒绝调用。
pub async fn history<E: Recorded>(
    db: &impl AsConnection,
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Result<Vec<AuditLogEntry>, DbErr> {
    history_with::<E>(db, &AuditTables::default(), id).await
}

/// 在指定 [`AuditTables`] 上查询不带 `#[tenant]` 的 `#[audit(history)]` 实体变更记录。
pub async fn history_with<E: Recorded>(
    db: &impl AsConnection,
    tables: &AuditTables,
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Result<Vec<AuditLogEntry>, DbErr> {
    let key = tuple_key(id.into().into_value_tuple());
    query_on(
        db.as_connection(),
        tables,
        &AuditLogQuery {
            kind: Some(KIND_ENTITY.to_owned()),
            subjects: vec![E::default().table_name().to_owned()],
            subject_id: Some(key),
            tenant_id: Some(String::new()),
            order_by_created_at_desc: true,
            ..AuditLogQuery::default()
        },
    )
    .await
}

/// 查询带 `#[tenant]` 的 `#[audit(history)]` 实体在当前租户下的变更记录；跨租户主键返回空列表。错误同 `TenantScoped::scoped`。
pub async fn history_in<E: TenantRecorded>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Result<Vec<AuditLogEntry>, AppErr> {
    history_in_with::<E>(tenant, db, &AuditTables::default(), id).await
}

/// 在指定 [`AuditTables`] 上查询带 `#[tenant]` 的 `#[audit(history)]` 实体在当前租户下的变更记录。
pub async fn history_in_with<E: TenantRecorded>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    tables: &AuditTables,
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Result<Vec<AuditLogEntry>, AppErr> {
    let tenant = value_text(&tenant_value::<E>(tenant)?);
    let key = tuple_key(id.into().into_value_tuple());
    let rows = query_on(
        db.as_connection(),
        tables,
        &AuditLogQuery {
            kind: Some(KIND_ENTITY.to_owned()),
            subjects: vec![E::default().table_name().to_owned()],
            subject_id: Some(key),
            tenant_id: Some(tenant),
            order_by_created_at_desc: true,
            ..AuditLogQuery::default()
        },
    )
    .await?;
    Ok(rows)
}

/// 在指定连接与 [`AuditTables`] 上按 [`AuditLogQuery`] 查询审计日志。
pub async fn query_on(
    db: &impl ConnectionTrait,
    tables: &AuditTables,
    query: &AuditLogQuery,
) -> Result<Vec<AuditLogEntry>, DbErr> {
    tables.validate()?;
    let mut select = Query::select();
    select.columns(row::Col::ALL).from(tables.audit_log_iden());
    if let Some(kind) = query.kind.as_deref().filter(|value| !value.is_empty()) {
        select.and_where(Expr::col(row::Col::Kind).eq(kind));
    } else if !query.exclude_kinds.is_empty() {
        select.and_where(Expr::col(row::Col::Kind).is_not_in(query.exclude_kinds.clone()));
    }
    if !query.subjects.is_empty() {
        select.and_where(Expr::col(row::Col::Subject).is_in(query.subjects.clone()));
    }
    if !query.exclude_subjects.is_empty() {
        select.and_where(Expr::col(row::Col::Subject).is_not_in(query.exclude_subjects.clone()));
    }
    if let Some(subject_id) = query.subject_id.as_deref() {
        select.and_where(Expr::col(row::Col::SubjectId).eq(subject_id));
    }
    if !query.actions.is_empty() {
        select.and_where(Expr::col(row::Col::Action).is_in(query.actions.clone()));
    }
    if let Some(search) = query.search.as_deref().filter(|text| !text.is_empty()) {
        select.cond_where(search::condition(search));
    }
    if let Some(tenant_id) = query.tenant_id.as_deref() {
        select.and_where(Expr::col(row::Col::TenantId).eq(tenant_id));
    }
    if !query.actors.is_empty() {
        let any = query.actors.iter().fold(Cond::any(), |any, actor| {
            let id = Expr::col(row::Col::ActorId).eq(actor.actor_id.as_str());
            match actor.actor_type.as_deref() {
                Some(actor_type) => any.add(
                    Cond::all()
                        .add(Expr::col(row::Col::ActorType).eq(actor_type))
                        .add(id),
                ),
                None => any.add(id),
            }
        });
        select.cond_where(any);
    }
    if let Some(from) = query.created_from {
        select.and_where(Expr::col(row::Col::CreatedAt).gte(from));
    }
    if let Some(to) = query.created_to {
        select.and_where(Expr::col(row::Col::CreatedAt).lt(to));
    }
    let backend = db.get_database_backend();
    if let Some(request_id) = query
        .request_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        apply_payload_filter(
            &mut select,
            backend,
            &AuditPayloadFilter::eq("request_id", request_id),
        )?;
    }
    for payload_filter in &query.payload_filters {
        apply_payload_filter(&mut select, backend, payload_filter)?;
    }
    let order = query.order.unwrap_or(if query.order_by_created_at_desc {
        AuditLogOrder::CreatedAtDesc
    } else {
        AuditLogOrder::IdDesc
    });
    let ascending = matches!(order, AuditLogOrder::CreatedAtAsc | AuditLogOrder::IdAsc);
    if let Some(cursor) = query.cursor {
        match cursor {
            AuditLogCursor::CreatedAt { created_at, id } => {
                // `created_at` 与 `id` 均非空，行值比较直接命中 `(created_at, id)` 联合索引。
                let lhs = Expr::tuple([Expr::col(row::Col::CreatedAt), Expr::col(row::Col::Id)]);
                let rhs = Expr::tuple([Expr::val(created_at), Expr::val(id)]);
                select.and_where(if ascending { lhs.gt(rhs) } else { lhs.lt(rhs) });
            }
            AuditLogCursor::Id(id) => {
                let col = Expr::col(row::Col::Id);
                select.and_where(if ascending { col.gt(id) } else { col.lt(id) });
            }
        }
    } else if let Some(before_id) = query.before_id {
        select.and_where(Expr::col(row::Col::Id).lt(before_id));
    }
    match order {
        AuditLogOrder::CreatedAtDesc => {
            select
                .order_by(row::Col::CreatedAt, Order::Desc)
                .order_by(row::Col::Id, Order::Desc);
        }
        AuditLogOrder::CreatedAtAsc => {
            select
                .order_by(row::Col::CreatedAt, Order::Asc)
                .order_by(row::Col::Id, Order::Asc);
        }
        AuditLogOrder::IdDesc => {
            select.order_by(row::Col::Id, Order::Desc);
        }
        AuditLogOrder::IdAsc => {
            select.order_by(row::Col::Id, Order::Asc);
        }
    }
    if let Some(limit) = query.limit {
        select.limit(limit);
    }
    let statement = db.get_database_backend().build(&select);
    let rows = db.query_all_raw(statement).await?;
    rows.iter()
        .map(|qr| row::Model::from_query_result(qr, "").and_then(entry))
        .collect()
}

/// 在指定连接与 [`AuditTables`] 上按主键 `id` 查询单条审计日志。
pub async fn find_by_id_on(
    db: &impl ConnectionTrait,
    tables: &AuditTables,
    id: i64,
) -> Result<Option<AuditLogEntry>, DbErr> {
    tables.validate()?;
    let select = Query::select()
        .columns(row::Col::ALL)
        .from(tables.audit_log_iden())
        .and_where(Expr::col(row::Col::Id).eq(id))
        .to_owned();
    let statement = db.get_database_backend().build(&select);
    let Some(qr) = db.query_one_raw(statement).await? else {
        return Ok(None);
    };
    let model = row::Model::from_query_result(&qr, "")?;
    entry(model).map(Some)
}

#[cfg(test)]
pub(super) async fn select_all_models(
    db: &impl ConnectionTrait,
    tables: &AuditTables,
) -> Result<Vec<row::Model>, DbErr> {
    tables.validate()?;
    let select = Query::select()
        .columns(row::Col::ALL)
        .from(tables.audit_log_iden())
        .to_owned();
    let statement = db.get_database_backend().build(&select);
    let rows = db.query_all_raw(statement).await?;
    rows.iter()
        .map(|qr| row::Model::from_query_result(qr, ""))
        .collect()
}

pub(super) fn entry(row: row::Model) -> Result<AuditLogEntry, DbErr> {
    let changes = serde_json::from_str(&row.changes)
        .map_err(|error| DbErr::Custom(format!("audit_log.changes is not JSON: {error}")))?;
    let present = |text: String| Some(text).filter(|text| !text.is_empty());
    Ok(AuditLogEntry {
        id: row.id,
        kind: row.kind,
        subject: row.subject,
        subject_id: row.subject_id,
        tenant_id: present(row.tenant_id),
        action: row.action,
        changes,
        actor_type: row.actor_type,
        actor_id: present(row.actor_id),
        created_at: row.created_at,
    })
}

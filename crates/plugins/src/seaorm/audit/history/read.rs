use super::diff::{tuple_key, value_text};
use super::{row, KIND_ENTITY};
use crate::seaorm::audit::{Audited, DateTimeUtc};
use crate::seaorm::tenant::{tenant_value, TenantScoped};
use crate::seaorm::AsConnection;
use kxed_core::{AppErr, TenantSource};
use sea_orm::sea_query::IntoValueTuple;
use sea_orm::{ColumnTrait, DbErr, EntityTrait, PrimaryKeyTrait, QueryFilter, QueryOrder, Select};

/// `kxed_audit_log` 的一行。实体变更的 `changes` 是 `{"before": {..}, "after": {..}, "redacted": [..]}`：update 只含变化的业务列，删除的 `before` 是删除前的整行业务列，`#[audit(redact)]` 的列只在 `redacted` 里出现列名；`audit::record` 的行是写入时的 payload。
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
    let rows = lines::<E>(id)
        .filter(row::Column::TenantId.eq(""))
        .all(db.as_connection())
        .await?;
    rows.into_iter().map(entry).collect()
}

/// 查询带 `#[tenant]` 的 `#[audit(history)]` 实体在当前租户下的变更记录；跨租户主键返回空列表。错误同 `TenantScoped::scoped`。
pub async fn history_in<E: TenantRecorded>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Result<Vec<AuditLogEntry>, AppErr> {
    let tenant = value_text(&tenant_value::<E>(tenant)?);
    let rows = lines::<E>(id)
        .filter(row::Column::TenantId.eq(tenant))
        .all(db.as_connection())
        .await?;
    Ok(rows.into_iter().map(entry).collect::<Result<_, _>>()?)
}

fn lines<E: Audited>(
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Select<row::Entity> {
    let key = tuple_key(id.into().into_value_tuple());
    row::Entity::find()
        .filter(row::Column::Kind.eq(KIND_ENTITY))
        .filter(row::Column::Subject.eq(E::default().table_name()))
        .filter(row::Column::SubjectId.eq(key))
        .order_by_desc(row::Column::CreatedAt)
        .order_by_desc(row::Column::Id)
}

pub(super) fn entry(row: row::Model) -> Result<AuditLogEntry, DbErr> {
    let changes = serde_json::from_str(&row.changes)
        .map_err(|error| DbErr::Custom(format!("kxed_audit_log.changes is not JSON: {error}")))?;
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

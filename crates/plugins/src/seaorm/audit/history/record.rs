//! 业务审计记录：应用在自己的事务里手写的 `kxed_audit_log` 行，`kind = "record"`，与实体变更、认证事件同表。

use super::read::{entry, AuditLogEntry};
use super::row;
use super::write::{write_log, LogLine};
use crate::seaorm::audit::current_actor;
use crate::seaorm::AsConnection;
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, QueryOrder};

pub const KIND_RECORD: &str = "record";
const MAX_ENTITY_BYTES: usize = 64;
const MAX_ACTION_BYTES: usize = 32;

/// 写一条业务记录：`entity` 是记录所属的业务对象（如表名或 Resource 名），`payload` 原样存进 `changes`，操作者取 `current_actor()`。
/// `db` 传事务（`ctx.transaction` 的 `txn`）时这一行随事务提交或回滚；`entity` 1 到 64 字节、`action` 1 到 32 字节，超出时返回 `DbErr::Custom`。
pub async fn record(
    db: &impl AsConnection,
    entity: &str,
    action: &str,
    payload: serde_json::Value,
) -> Result<(), DbErr> {
    within("entity", entity, MAX_ENTITY_BYTES)?;
    within("action", action, MAX_ACTION_BYTES)?;
    let line = LogLine {
        kind: KIND_RECORD,
        subject: entity,
        subject_id: "",
        tenant_id: "",
        action,
        changes: payload,
        actor: &current_actor(),
    };
    write_log(db.as_connection(), line).await
}

/// `entity` 名下经 [`record`] 写入的全部记录，新的在前；`changes` 是写入时的 `payload`。
pub async fn records(db: &impl AsConnection, entity: &str) -> Result<Vec<AuditLogEntry>, DbErr> {
    let rows = row::Entity::find()
        .filter(row::Column::Kind.eq(KIND_RECORD))
        .filter(row::Column::Subject.eq(entity))
        .order_by_desc(row::Column::CreatedAt)
        .order_by_desc(row::Column::Id)
        .all(db.as_connection())
        .await?;
    rows.into_iter().map(entry).collect()
}

/// SQLite 不按 `VARCHAR(n)` 截断或拒绝，长度在这里统一核对，四种后端给出同一结论。
fn within(name: &str, value: &str, limit: usize) -> Result<(), DbErr> {
    if value.is_empty() || value.len() > limit {
        return Err(DbErr::Custom(format!(
            "audit::record needs an {name} of 1 to {limit} bytes"
        )));
    }
    Ok(())
}

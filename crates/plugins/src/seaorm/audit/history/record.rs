//! 业务审计记录：应用在自己的事务里手写的审计日志行，`kind = "record"`，与实体变更、认证事件同表。

use super::AuditTables;
use super::read::{AuditLogEntry, AuditLogQuery, query_on};
use super::write::{LogLine, write_log_to};
use crate::seaorm::AsConnection;
use crate::seaorm::audit::current_actor;
use sea_orm::DbErr;

pub const KIND_RECORD: &str = "record";
const MAX_ENTITY_BYTES: usize = 64;
const MAX_SUBJECT_ID_BYTES: usize = 255;
const MAX_ACTION_BYTES: usize = 32;

/// 写一条业务记录到默认审计日志表：`entity` 是记录所属的业务对象（如表名或 Resource 名），`payload` 原样存进 `changes`，操作者取 `current_actor()`。
/// `db` 传事务（`ctx.transaction` 的 `txn`）时这一行随事务提交或回滚；`entity` 1 到 64 字节、`action` 1 到 32 字节，超出时返回 `DbErr::Custom`。
pub async fn record(
    db: &impl AsConnection,
    entity: &str,
    action: &str,
    payload: serde_json::Value,
) -> Result<(), DbErr> {
    record_with_subject_to(db, &AuditTables::default(), entity, "", action, payload).await
}

/// 写一条业务记录到指定 [`AuditTables`]。
pub async fn record_with(
    db: &impl AsConnection,
    tables: &AuditTables,
    entity: &str,
    action: &str,
    payload: serde_json::Value,
) -> Result<(), DbErr> {
    record_with_subject_to(db, tables, entity, "", action, payload).await
}

/// 写一条带 `subject_id` 的业务记录到默认审计日志表，便于操作日志页按对象标识精确检索。
/// `subject_id` 允许为空，非空时最长 255 字节；其余校验与事务行为同 [`record`]。
pub async fn record_with_subject(
    db: &impl AsConnection,
    entity: &str,
    subject_id: &str,
    action: &str,
    payload: serde_json::Value,
) -> Result<(), DbErr> {
    record_with_subject_to(
        db,
        &AuditTables::default(),
        entity,
        subject_id,
        action,
        payload,
    )
    .await
}

/// 写一条带 `subject_id` 的业务记录到指定 [`AuditTables`]。
pub async fn record_with_subject_to(
    db: &impl AsConnection,
    tables: &AuditTables,
    entity: &str,
    subject_id: &str,
    action: &str,
    payload: serde_json::Value,
) -> Result<(), DbErr> {
    within("entity", entity, MAX_ENTITY_BYTES)?;
    within("action", action, MAX_ACTION_BYTES)?;
    if subject_id.len() > MAX_SUBJECT_ID_BYTES {
        return Err(DbErr::Custom(format!(
            "audit::record subject_id must be at most {MAX_SUBJECT_ID_BYTES} bytes"
        )));
    }
    let line = LogLine {
        kind: KIND_RECORD,
        subject: entity,
        subject_id,
        tenant_id: "",
        action,
        changes: payload,
        actor: &current_actor(),
    };
    write_log_to(db.as_connection(), tables, line).await
}

/// `entity` 名下经 [`record`] 写入的全部记录，新的在前；`changes` 是写入时的 `payload`。
pub async fn records(db: &impl AsConnection, entity: &str) -> Result<Vec<AuditLogEntry>, DbErr> {
    records_with(db, &AuditTables::default(), entity).await
}

/// 在指定 [`AuditTables`] 上读取 `entity` 名下的全部业务审计记录，新的在前。
pub async fn records_with(
    db: &impl AsConnection,
    tables: &AuditTables,
    entity: &str,
) -> Result<Vec<AuditLogEntry>, DbErr> {
    query_on(
        db.as_connection(),
        tables,
        &AuditLogQuery {
            kind: Some(KIND_RECORD.to_owned()),
            subjects: vec![entity.to_owned()],
            order_by_created_at_desc: true,
            ..AuditLogQuery::default()
        },
    )
    .await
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

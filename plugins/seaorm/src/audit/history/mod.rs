//! `#[audit(history)]` 的变更历史：update 与删除在执行语句的同一个连接上写 `kxed_audit_log`，`audit::history` 按时间倒序读回。

mod diff;
#[cfg(feature = "migration")]
mod migration;
pub(crate) mod row;
#[cfg(any(feature = "migration", test))]
pub(crate) mod table;

#[cfg(feature = "migration")]
pub use migration::history_migrations;

use super::{current_actor, now, Actor, Audited, DateTimeUtc};
use crate::AsConnection;
use diff::{changed, row_key, snapshot, tuple_key, Changes};
use sea_orm::sea_query::{IntoCondition, IntoValueTuple};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait,
    Iterable, PrimaryKeyToColumn, PrimaryKeyTrait, QueryFilter, QueryOrder, QuerySelect,
};

/// `kind` 列的取值：实体变更与认证事件写同一张表。
pub const KIND_ENTITY: &str = "entity";
pub const KIND_AUTH: &str = "auth";

/// `kxed_audit_log` 的一行。`changes` 是 `{"before": {..}, "after": {..}, "redacted": [..]}`：
/// update 只含变化的业务列，删除的 `before` 是删除前的整行业务列，`#[audit(redact)]` 的列只在 `redacted` 里出现列名。
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AuditLogEntry {
    pub id: i64,
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    pub action: String,
    pub changes: serde_json::Value,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub created_at: DateTimeUtc,
}

/// 只由 `#[audit(history)]` 实现，[`history`] 据此在类型检查时拒绝没有声明 `history` 的实体。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no change history",
    label = "audit::history reads entities declared with #[audit(history)]",
    note = "add `history` to the #[audit(..)] attribute of this entity"
)]
pub trait Recorded: Audited {}

/// 一个 `#[audit(history)]` 实体主键为 `id` 的变更历史，新的在前；对没有声明 `history` 的实体调用编译失败。
pub async fn history<E: Recorded>(
    db: &impl AsConnection,
    id: impl Into<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>,
) -> Result<Vec<AuditLogEntry>, DbErr> {
    let key = tuple_key(id.into().into_value_tuple());
    let rows = row::Entity::find()
        .filter(row::Column::Kind.eq(KIND_ENTITY))
        .filter(row::Column::Subject.eq(E::default().table_name()))
        .filter(row::Column::SubjectId.eq(key))
        .order_by_desc(row::Column::CreatedAt)
        .order_by_desc(row::Column::Id)
        .all(db.as_connection())
        .await?;
    rows.into_iter().map(entry).collect()
}

fn entry(row: row::Model) -> Result<AuditLogEntry, DbErr> {
    let changes = serde_json::from_str(&row.changes)
        .map_err(|error| DbErr::Custom(format!("kxed_audit_log.changes is not JSON: {error}")))?;
    Ok(AuditLogEntry {
        id: row.id,
        kind: row.kind,
        subject: row.subject,
        subject_id: row.subject_id,
        action: row.action,
        changes,
        actor_type: row.actor_type,
        actor_id: Some(row.actor_id).filter(|id| !id.is_empty()),
        created_at: row.created_at,
    })
}

/// 写一行日志，调用方传入的连接决定它与业务语句是否同事务；认证事件经它写入 `kind = KIND_AUTH` 的行。
#[doc(hidden)]
pub async fn write_log(
    db: &impl ConnectionTrait,
    kind: &str,
    subject: &str,
    subject_id: &str,
    action: &str,
    changes: serde_json::Value,
    actor: &Actor,
) -> Result<(), DbErr> {
    let line = row::ActiveModel {
        id: ActiveValue::NotSet,
        kind: ActiveValue::Set(kind.to_owned()),
        subject: ActiveValue::Set(subject.to_owned()),
        subject_id: ActiveValue::Set(subject_id.to_owned()),
        action: ActiveValue::Set(action.to_owned()),
        changes: ActiveValue::Set(changes.to_string()),
        actor_type: ActiveValue::Set(actor.actor_type().to_owned()),
        actor_id: ActiveValue::Set(actor.id().unwrap_or_default().to_owned()),
        created_at: ActiveValue::Set(now()),
    };
    row::Entity::insert(line).exec_without_returning(db).await?;
    Ok(())
}

/// `#[audit(history)]` 生成的 `before_save`：先盖章，update 再按主键锁读旧行，有变化的业务列时写一行 `update`。
#[doc(hidden)]
pub async fn recorded_save<A, C>(model: A, db: &C, insert: bool) -> Result<A, DbErr>
where
    A: ActiveModelTrait + Send,
    A::Entity: Audited,
    C: ConnectionTrait,
{
    let model = super::before_save(model, insert)?;
    if insert {
        return Ok(model);
    }
    let Some(condition) = key_condition(&model) else {
        return Ok(model);
    };
    let old = <A::Entity as EntityTrait>::find()
        .filter(condition)
        .lock_exclusive()
        .one(db)
        .await?;
    if let Some(old) = old {
        let changes = changed(&model, &old);
        if !changes.is_empty() {
            record::<A::Entity>(db, "update", &row_key::<A::Entity>(&old), changes).await?;
        }
    }
    Ok(model)
}

/// 删除类语句之前锁读将受影响的行；实体没有声明 `history` 时不读。
pub(crate) async fn affected<E: Audited>(
    db: &impl ConnectionTrait,
    condition: impl IntoCondition,
) -> Result<Vec<E::Model>, DbErr> {
    if !E::HISTORY {
        return Ok(Vec::new());
    }
    E::find().filter(condition).lock_exclusive().all(db).await
}

/// `delete` 与 `force_delete` 记下删除前的整行，`restore` 只记操作。
pub(crate) async fn record_rows<E: Audited>(
    db: &impl ConnectionTrait,
    action: &str,
    rows: &[E::Model],
) -> Result<(), DbErr> {
    for row in rows {
        let changes = if action == "restore" {
            Changes::default()
        } else {
            snapshot::<E>(row)
        };
        record::<E>(db, action, &row_key::<E>(row), changes).await?;
    }
    Ok(())
}

async fn record<E: Audited>(
    db: &impl ConnectionTrait,
    action: &str,
    key: &str,
    changes: Changes,
) -> Result<(), DbErr> {
    let table = E::default().table_name();
    let actor = current_actor();
    write_log(
        db,
        KIND_ENTITY,
        table,
        key,
        action,
        changes.into_json(),
        &actor,
    )
    .await
}

fn key_condition<A: ActiveModelTrait>(model: &A) -> Option<Condition> {
    let keys = <<A::Entity as EntityTrait>::PrimaryKey as Iterable>::iter();
    keys.map(|key| key.into_column())
        .try_fold(Condition::all(), |all, column| {
            model
                .get(column)
                .into_value()
                .map(|value| all.add(column.eq(value)))
        })
}

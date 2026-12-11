use super::diff::{between, changed, row_key, snapshot, value_text, Changes};
use super::{row, AuditTables, KIND_ENTITY};
use crate::seaorm::audit::{current_actor, now, Actor, Audited};
use sea_orm::sea_query::{Expr, IntoCondition, Query};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, Iterable,
    ModelTrait, PrimaryKeyToColumn, QueryFilter, QuerySelect, Value,
};
use std::collections::HashMap;

/// 单条多行 `INSERT` 最多写入 64 行（10 列/行 = 640 绑定参数，兼容 SQLite/PG/MySQL/TiDB 参数上限）。
const AUDIT_INSERT_CHUNK_SIZE: usize = 64;

/// 审计日志表的一行写入内容；`tenant_id` 是空串表示不属于租户。
#[doc(hidden)]
pub struct LogLine<'a> {
    pub kind: &'a str,
    pub subject: &'a str,
    pub subject_id: &'a str,
    pub tenant_id: &'a str,
    pub action: &'a str,
    pub changes: serde_json::Value,
    pub actor: &'a Actor,
}

/// 写一行日志到默认审计日志表，调用方传入的连接决定它与业务语句是否同事务；认证事件经它写入 `kind = KIND_AUTH` 的行。
#[doc(hidden)]
pub async fn write_log(db: &impl ConnectionTrait, line: LogLine<'_>) -> Result<(), DbErr> {
    write_log_to(db, &AuditTables::default(), line).await
}

/// 写一行日志到指定的 [`AuditTables`]，调用方传入的连接决定它与业务语句是否同事务。
pub async fn write_log_to(
    db: &impl ConnectionTrait,
    tables: &AuditTables,
    line: LogLine<'_>,
) -> Result<(), DbErr> {
    tables.validate()?;
    let insert = Query::insert()
        .into_table(tables.audit_log_iden())
        .columns(row::Col::ALL)
        .values_panic([
            Value::from(kxed_utils::id::next_id_i64()).into(),
            Value::from(line.kind.to_owned()).into(),
            Value::from(line.subject.to_owned()).into(),
            Value::from(line.subject_id.to_owned()).into(),
            Value::from(line.tenant_id.to_owned()).into(),
            Value::from(line.action.to_owned()).into(),
            Value::from(line.changes.to_string()).into(),
            Value::from(line.actor.actor_type().to_owned()).into(),
            Value::from(line.actor.id().unwrap_or_default().to_owned()).into(),
            Value::from(now()).into(),
        ])
        .to_owned();
    let statement = db.get_database_backend().build(&insert);
    db.execute_raw(statement).await?;
    Ok(())
}

/// 批量写多行日志到指定的 [`AuditTables`]，按 64 行分块生成多行 `INSERT` 语句。
pub async fn write_logs_to(
    db: &impl ConnectionTrait,
    tables: &AuditTables,
    lines: &[LogLine<'_>],
) -> Result<(), DbErr> {
    if lines.is_empty() {
        return Ok(());
    }
    tables.validate()?;
    let timestamp = now();
    let backend = db.get_database_backend();
    for chunk in lines.chunks(AUDIT_INSERT_CHUNK_SIZE) {
        let mut insert = Query::insert();
        insert
            .into_table(tables.audit_log_iden())
            .columns(row::Col::ALL);
        for line in chunk {
            insert.values_panic([
                Value::from(kxed_utils::id::next_id_i64()).into(),
                Value::from(line.kind.to_owned()).into(),
                Value::from(line.subject.to_owned()).into(),
                Value::from(line.subject_id.to_owned()).into(),
                Value::from(line.tenant_id.to_owned()).into(),
                Value::from(line.action.to_owned()).into(),
                Value::from(line.changes.to_string()).into(),
                Value::from(line.actor.actor_type().to_owned()).into(),
                Value::from(line.actor.id().unwrap_or_default().to_owned()).into(),
                Value::from(timestamp).into(),
            ]);
        }
        let statement = backend.build(&insert);
        db.execute_raw(statement).await?;
    }
    Ok(())
}

/// 探测指定审计日志表是否存在且可读（`SELECT 1 FROM <table> WHERE 1 = 0`）。
pub async fn probe_table(db: &impl ConnectionTrait, tables: &AuditTables) -> Result<(), DbErr> {
    tables.validate()?;
    let probe = Query::select()
        .expr(Expr::val(1))
        .from(tables.audit_log_iden())
        .and_where(Expr::cust("1 = 0"))
        .to_owned();
    let statement = db.get_database_backend().build(&probe);
    db.execute_raw(statement).await?;
    Ok(())
}

/// `#[audit(history)]` 生成的 `before_save`：先盖章，update 按主键锁读存量记录，业务列发生变化时写入一条 `update` 审计日志。
/// 生成的 `update`、`save` 与 `update_in`、`update_checked` 将该钩子与随后的 UPDATE 置于同一事务内。
#[doc(hidden)]
pub async fn recorded_save<A, C>(model: A, db: &C, insert: bool) -> Result<A, DbErr>
where
    A: ActiveModelTrait + Send,
    A::Entity: Audited,
    C: ConnectionTrait,
{
    let model = super::super::before_save(model, insert)?;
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
            record::<A::Entity>(db, "update", &old, changes).await?;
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
    if rows.is_empty() {
        return Ok(());
    }
    let entries = rows
        .iter()
        .map(|row| {
            let changes = if action == "restore" {
                Changes::default()
            } else {
                snapshot::<E>(row)
            };
            pending_entry::<E>(row, changes)
        })
        .collect::<Vec<_>>();
    write_entity_batch::<E>(db, action, &entries).await
}

/// 批量 update 按主键对上写前与写后的行，有业务列变化的行分块多行写入 `update`。
pub(crate) async fn record_changes<E: Audited>(
    db: &impl ConnectionTrait,
    before: &[E::Model],
    after: &[E::Model],
) -> Result<(), DbErr> {
    if before.is_empty() || after.is_empty() {
        return Ok(());
    }
    let mut after_by_key: HashMap<String, &E::Model> = HashMap::with_capacity(after.len());
    for new in after {
        after_by_key.entry(row_key::<E>(new)).or_insert(new);
    }
    let mut entries = Vec::with_capacity(before.len());
    for old in before {
        let key = row_key::<E>(old);
        let Some(new) = after_by_key.get(&key) else {
            continue;
        };
        let changes = between::<E>(old, new);
        if !changes.is_empty() {
            entries.push(pending_entry_with_key::<E>(key, old, changes));
        }
    }
    write_entity_batch::<E>(db, "update", &entries).await
}

struct PendingEntry {
    subject_id: String,
    tenant_id: String,
    changes: String,
}

fn pending_entry<E: Audited>(row: &E::Model, changes: Changes) -> PendingEntry {
    pending_entry_with_key::<E>(row_key::<E>(row), row, changes)
}

fn pending_entry_with_key<E: Audited>(
    subject_id: String,
    row: &E::Model,
    changes: Changes,
) -> PendingEntry {
    let tenant_id = E::TENANT_COLUMN
        .map(|column| value_text(&row.get(column)))
        .unwrap_or_default();
    PendingEntry {
        subject_id,
        tenant_id,
        changes: changes.into_json().to_string(),
    }
}

async fn write_entity_batch<E: Audited>(
    db: &impl ConnectionTrait,
    action: &str,
    entries: &[PendingEntry],
) -> Result<(), DbErr> {
    if entries.is_empty() {
        return Ok(());
    }
    let tables = AuditTables::default();
    tables.validate()?;
    let subject = E::default().table_name();
    let actor = current_actor();
    let actor_type = actor.actor_type();
    let actor_id = actor.id().unwrap_or_default();
    let timestamp = now();
    let backend = db.get_database_backend();
    for chunk in entries.chunks(AUDIT_INSERT_CHUNK_SIZE) {
        let mut insert = Query::insert();
        insert
            .into_table(tables.audit_log_iden())
            .columns(row::Col::ALL);
        for entry in chunk {
            insert.values_panic([
                Value::from(kxed_utils::id::next_id_i64()).into(),
                Value::from(KIND_ENTITY.to_owned()).into(),
                Value::from(subject.to_owned()).into(),
                Value::from(entry.subject_id.clone()).into(),
                Value::from(entry.tenant_id.clone()).into(),
                Value::from(action.to_owned()).into(),
                Value::from(entry.changes.clone()).into(),
                Value::from(actor_type.to_owned()).into(),
                Value::from(actor_id.to_owned()).into(),
                Value::from(timestamp).into(),
            ]);
        }
        let statement = backend.build(&insert);
        db.execute_raw(statement).await?;
    }
    Ok(())
}

async fn record<E: Audited>(
    db: &impl ConnectionTrait,
    action: &str,
    row: &E::Model,
    changes: Changes,
) -> Result<(), DbErr> {
    let tenant = E::TENANT_COLUMN
        .map(|column| value_text(&row.get(column)))
        .unwrap_or_default();
    let line = LogLine {
        kind: KIND_ENTITY,
        subject: E::default().table_name(),
        subject_id: &row_key::<E>(row),
        tenant_id: &tenant,
        action,
        changes: changes.into_json(),
        actor: &current_actor(),
    };
    write_log(db, line).await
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

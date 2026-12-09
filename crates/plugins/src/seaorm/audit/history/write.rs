use super::diff::{between, changed, row_key, snapshot, value_text, Changes};
use super::{row, AuditTables, KIND_ENTITY};
use crate::seaorm::audit::{current_actor, now, Actor, Audited};
use sea_orm::sea_query::{Expr, IntoCondition, Query};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, Iterable,
    ModelTrait, PrimaryKeyToColumn, QueryFilter, QuerySelect, Value,
};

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
    for row in rows {
        let changes = if action == "restore" {
            Changes::default()
        } else {
            snapshot::<E>(row)
        };
        record::<E>(db, action, row, changes).await?;
    }
    Ok(())
}

/// 批量 update 按主键对上写前与写后的行，有业务列变化的行各写一条 `update`。
pub(crate) async fn record_changes<E: Audited>(
    db: &impl ConnectionTrait,
    before: &[E::Model],
    after: &[E::Model],
) -> Result<(), DbErr> {
    for old in before {
        let key = row_key::<E>(old);
        let Some(new) = after.iter().find(|new| row_key::<E>(new) == key) else {
            continue;
        };
        let changes = between::<E>(old, new);
        if !changes.is_empty() {
            record::<E>(db, "update", old, changes).await?;
        }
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

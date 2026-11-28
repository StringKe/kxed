use super::stamp::{now, Stamped};
use super::{history, Audited};
use crate::seaorm::AsConnection;
use kxed_core::AppErr;
use sea_orm::sea_query::{Expr, IntoCondition};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DbErr, DeleteResult, EntityTrait, IdenStatic,
    InsertMany, Iterable, ModelTrait, PrimaryKeyToColumn, QueryFilter, QueryOrder, QuerySelect,
    QueryTrait, Select, TransactionTrait, UpdateMany, UpdateResult, Value,
};
use std::time::Duration;

/// `insert_many` 不经过 `ActiveModelBehavior`，逐个按 insert 规则盖章后再交给 SeaORM。
pub fn insert_many_stamped<A, I>(models: I) -> Result<InsertMany<A>, DbErr>
where
    A: ActiveModelTrait,
    A::Entity: Audited,
    I: IntoIterator<Item = A>,
{
    let stamp = Stamped::current::<A::Entity>()?;
    let models = models
        .into_iter()
        .map(|model| stamp.insert(model))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(<A::Entity as EntityTrait>::insert_many(models))
}

/// 给调用方构造的 `update_many` 追加 updated_*；筛选条件由调用方决定。
/// 语句已给任一审计列赋值时拒绝：SeaORM 无法从 `UpdateMany` 删除赋值，放行会改写创建者或删除状态。
pub fn update_many_stamped<E: Audited>(update: UpdateMany<E>) -> Result<UpdateMany<E>, DbErr> {
    let columns = E::COLUMNS;
    let audited = columns
        .created()
        .into_iter()
        .chain(columns.updated())
        .chain(columns.deleted());
    for column in audited {
        let name = column.as_str();
        if update
            .as_query()
            .get_values()
            .iter()
            .any(|(assigned, _)| assigned.inner() == name)
        {
            return Err(DbErr::Custom(format!(
                "update_many_stamped on {} does not accept an assignment to audit column {name}",
                E::default().table_name()
            )));
        }
    }
    let stamp = Stamped::current::<E>()?;
    Ok(assign(update, columns.updated(), stamp.values()))
}

/// [`update_many_stamped`] 加上 `condition`，`#[audit(history)]` 实体在同一事务内锁读命中行，执行 UPDATE 后按主键回读，有业务列变化的行各写一条 `update` 变更记录。赋值给主键列时返回 `DbErr::Custom`。
pub async fn update_many_recorded<E: Audited>(
    db: &impl AsConnection,
    update: UpdateMany<E>,
    condition: impl IntoCondition,
) -> Result<UpdateResult, DbErr> {
    let keys: Vec<E::Column> = E::PrimaryKey::iter().map(|key| key.into_column()).collect();
    let assigned = update.as_query().get_values();
    if let Some(key) = keys.iter().find(|key| {
        assigned
            .iter()
            .any(|(column, _)| column.inner() == key.as_str())
    }) {
        return Err(DbErr::Custom(format!(
            "update_many_recorded on {} does not accept an assignment to primary key column {}",
            E::default().table_name(),
            key.as_str()
        )));
    }
    let condition = condition.into_condition();
    let update = update_many_stamped(update)?.filter(condition.clone());
    history::recorded!(E::HISTORY, db.as_connection(), |conn| {
        let rows = history::affected::<E>(conn, condition).await?;
        let updated = update.exec(conn).await?;
        if !rows.is_empty() {
            let after = E::find()
                .filter(primary_keys::<E>(&keys, &rows))
                .all(conn)
                .await?;
            history::record_changes::<E>(conn, &rows, &after).await?;
        }
        Ok(updated)
    })
}

/// 只命中未删除的行，同一语句写 updated_* 与 deleted_*，重复删除不改写第一次的删除者。
/// `db` 收连接池、事务或它们的 `Arc`（`&ctx.db()?`、事务闭包里的 `&txn`），见 [`AsConnection`]。
/// `#[audit(history)]` 实体在同一事务内锁读命中行，语句执行后逐行写入 `delete` 变更记录。
pub async fn soft_delete<E: Audited>(
    db: &impl AsConnection,
    condition: impl IntoCondition,
) -> Result<UpdateResult, DbErr> {
    let stamp = Stamped::current::<E>()?;
    let columns = E::COLUMNS;
    // 调用方的条件可能是 `Condition::any()`，直接 `add` 会把未删条件并成 OR，所以另包一层 AND。
    let condition = Condition::all()
        .add(condition.into_condition())
        .add(columns.deleted_at.is_null());
    let update = assign(E::update_many(), columns.updated(), stamp.values());
    let update = assign(update, columns.deleted(), stamp.values()).filter(condition.clone());
    history::recorded!(E::HISTORY, db.as_connection(), |conn| {
        let rows = history::affected::<E>(conn, condition).await?;
        let updated = update.exec(conn).await?;
        history::record_rows::<E>(conn, "delete", &rows).await?;
        Ok(updated)
    })
}

/// 只命中已软删除的行，清空 deleted_* 并写 updated_*；审计日志动作为 `restore`。
pub async fn restore<E: Audited>(
    db: &impl AsConnection,
    condition: impl IntoCondition,
) -> Result<UpdateResult, DbErr> {
    let stamp = Stamped::current::<E>()?;
    let columns = E::COLUMNS;
    let condition = Condition::all()
        .add(condition.into_condition())
        .add(columns.deleted_at.is_not_null());
    let update = assign(E::update_many(), columns.updated(), stamp.values());
    let update = assign(update, columns.deleted(), stamp.nulls()).filter(condition.clone());
    history::recorded!(E::HISTORY, db.as_connection(), |conn| {
        let rows = history::affected::<E>(conn, condition).await?;
        let updated = update.exec(conn).await?;
        history::record_rows::<E>(conn, "restore", &rows).await?;
        Ok(updated)
    })
}

/// 物理删除，不区分行是否已软删除；审计日志动作为 `force_delete`。
pub async fn force_delete<E: Audited>(
    db: &impl AsConnection,
    condition: impl IntoCondition,
) -> Result<DeleteResult, DbErr> {
    let condition = condition.into_condition();
    history::recorded!(E::HISTORY, db.as_connection(), |conn| {
        let rows = history::affected::<E>(conn, condition.clone()).await?;
        let deleted = E::delete_many().filter(condition).exec(conn).await?;
        history::record_rows::<E>(conn, "force_delete", &rows).await?;
        Ok(deleted)
    })
}

/// 物理删除 `deleted_at` 早于 `now - older_than` 的软删除行，按主键升序每批至多 `batch_size` 行、每批一个事务，返回删除总数。
/// 与 [`force_delete`] 一样不加租户条件，是跨租户的维护操作；删除语句再带一次截止条件，两条语句之间被 `restore` 的行不受影响。
pub async fn prune_deleted<E: Audited>(
    db: &impl AsConnection<Connection: TransactionTrait>,
    older_than: Duration,
    batch_size: u64,
) -> Result<u64, AppErr> {
    if batch_size == 0 {
        return Err(AppErr::wiring(
            "audit::prune_deleted needs a batch_size of at least 1",
        ));
    }
    let cutoff = i64::try_from(older_than.as_micros())
        .ok()
        .and_then(|micros| now().checked_sub(time::Duration::microseconds(micros)));
    let Some(cutoff) = cutoff else {
        return Ok(0);
    };
    let expired = E::COLUMNS.deleted_at.lt(cutoff);
    let keys: Vec<E::Column> = E::PrimaryKey::iter().map(|key| key.into_column()).collect();
    let mut removed = 0;
    loop {
        let transaction = db.as_connection().begin().await?;
        let ordered = keys
            .iter()
            .fold(E::find(), |select, key| select.order_by_asc(*key));
        let rows = ordered
            .filter(expired.clone())
            .limit(batch_size)
            .all(&transaction)
            .await?;
        let fetched = rows.len() as u64;
        if fetched > 0 {
            removed += E::delete_many()
                .filter(primary_keys::<E>(&keys, &rows))
                .filter(expired.clone())
                .exec(&transaction)
                .await?
                .rows_affected;
        }
        transaction.commit().await?;
        if fetched < batch_size {
            return Ok(removed);
        }
    }
}

/// 单列主键写成 `IN`，复合主键逐行写成各列相等的析取。
fn primary_keys<E: EntityTrait>(keys: &[E::Column], rows: &[E::Model]) -> Condition {
    if let [key] = keys {
        return Condition::all().add(key.is_in(rows.iter().map(|row| row.get(*key))));
    }
    rows.iter().fold(Condition::any(), |any, row| {
        let row = keys
            .iter()
            .fold(Condition::all(), |all, key| all.add(key.eq(row.get(*key))));
        any.add(row)
    })
}

pub fn find_visible<E: Audited>() -> Select<E> {
    E::find().filter(E::COLUMNS.deleted_at.is_null())
}

pub fn find_deleted<E: Audited>() -> Select<E> {
    E::find().filter(E::COLUMNS.deleted_at.is_not_null())
}

fn assign<E: EntityTrait>(
    update: UpdateMany<E>,
    columns: [E::Column; 3],
    values: [Value; 3],
) -> UpdateMany<E> {
    columns
        .into_iter()
        .zip(values)
        .fold(update, |update, (column, value)| {
            update.col_expr(column, Expr::val(value))
        })
}

use super::stamp::Stamped;
use super::Audited;
use crate::AsConnection;
use sea_orm::sea_query::{Expr, IntoCondition};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DbErr, DeleteResult, EntityTrait, IdenStatic, InsertMany,
    QueryFilter, QueryTrait, Select, UpdateMany, UpdateResult, Value,
};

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

/// 只命中未删除的行，同一语句写 updated_* 与 deleted_*，重复删除不改写第一次的删除者。
/// `db` 收连接池、事务或它们的 `Arc`（`&ctx.db()?`、事务闭包里的 `&txn`），见 [`AsConnection`]。
pub async fn soft_delete<E: Audited>(
    db: &impl AsConnection,
    condition: impl IntoCondition,
) -> Result<UpdateResult, DbErr> {
    let stamp = Stamped::current::<E>()?;
    let columns = E::COLUMNS;
    let update = assign(E::update_many(), columns.updated(), stamp.values());
    assign(update, columns.deleted(), stamp.values())
        .filter(condition)
        .filter(columns.deleted_at.is_null())
        .exec(db.as_connection())
        .await
}

/// 只命中已软删除的行，清空 deleted_* 并写 updated_*。
pub async fn restore<E: Audited>(
    db: &impl AsConnection,
    condition: impl IntoCondition,
) -> Result<UpdateResult, DbErr> {
    let stamp = Stamped::current::<E>()?;
    let columns = E::COLUMNS;
    let update = assign(E::update_many(), columns.updated(), stamp.values());
    assign(update, columns.deleted(), stamp.nulls())
        .filter(condition)
        .filter(columns.deleted_at.is_not_null())
        .exec(db.as_connection())
        .await
}

/// 物理删除，不区分行是否已软删除。
pub async fn force_delete<E: Audited>(
    db: &impl AsConnection,
    condition: impl IntoCondition,
) -> Result<DeleteResult, DbErr> {
    E::delete_many()
        .filter(condition)
        .exec(db.as_connection())
        .await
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

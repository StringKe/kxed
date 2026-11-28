//! 乐观锁：`#[lock_version]` 声明版本列并生成 `model.update_checked(db)`，只在版本仍是读到的那个值时写入并把版本加一。

use crate::seaorm::AsConnection;
use kxed_core::{AppErr, StatusCode};
use sea_orm::{
    ActiveModelBehavior, ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr,
    EntityName, EntityTrait, IntoActiveModel, QueryFilter, Value,
};

/// 版本冲突：记录在读出之后被别人改过或删掉。409，客户端重新读取再提交。
pub const VERSION_CONFLICT: &str = "database_version_conflict";

type ModelOf<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Model;
type ColumnOf<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Column;

/// 由 `#[lock_version]` 实现，`VERSION` 是 `i64` 版本列。
pub trait LockVersion: EntityTrait {
    const VERSION: Self::Column;
    /// 同时声明 `#[audit(history)]` 时，`update_checked` 将审计日志写入与 UPDATE 置于同一事务内。
    #[doc(hidden)]
    const RECORDED: bool = false;
}

/// `model.update_checked(db)` 的泛型入口：WHERE 匹配 `model` 持有的版本号与主键，SET 将版本加一，版本不符或记录不存在时返回 409 `database_version_conflict`。
/// 版本列要带读到的值，没有时是 [`AppErr::wiring`] 的 500。不带租户条件：`#[tenant]` 实体用 `model.update_checked(&ctx, db)`，泛型代码用 [`crate::seaorm::tenant::update_checked_in`]。
pub async fn update_checked<A>(db: &impl AsConnection, model: A) -> Result<ModelOf<A>, AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: LockVersion,
    ModelOf<A>: IntoActiveModel<A>,
{
    crate::seaorm::audit::history::recorded!(A::Entity::RECORDED, db.as_connection(), |conn| {
        checked(conn, model, None).await
    })
}

/// `pinned` 是同时进 WHERE 与 SET 的一列，租户版本用它把行限定并留在当前租户。
pub(crate) async fn checked<A, C>(
    db: &C,
    model: A,
    pinned: Option<(ColumnOf<A>, Value)>,
) -> Result<ModelOf<A>, AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: LockVersion,
    ModelOf<A>: IntoActiveModel<A>,
    C: ConnectionTrait,
{
    let version = <A::Entity as LockVersion>::VERSION;
    let table = || A::Entity::default().table_name().to_owned();
    let Some(Value::BigInt(Some(seen))) = model.get(version).into_value() else {
        return Err(AppErr::wiring(format!(
            "update_checked on {} needs the lock version the record was read at",
            table()
        )));
    };
    let next = seen
        .checked_add(1)
        .ok_or_else(|| AppErr::invariant(format!("lock version of {} overflowed", table())))?;
    let mut model = ActiveModelBehavior::before_save(model, db, false).await?;
    model.try_set(version, Value::BigInt(Some(next)))?;
    let mut condition = Condition::all().add(version.eq(seen));
    if let Some((column, value)) = pinned {
        model.try_set(column, value.clone())?;
        condition = condition.add(column.eq(value));
    }
    let update = <A::Entity as EntityTrait>::update(model).validate()?;
    let updated = match update.filter(condition).exec(db).await {
        Err(DbErr::RecordNotUpdated) => {
            let message = "record was changed or deleted after it was read";
            return Err(AppErr::new(StatusCode::CONFLICT, message).with_code(VERSION_CONFLICT));
        }
        updated => updated?,
    };
    Ok(A::after_save(updated, db, false).await?)
}

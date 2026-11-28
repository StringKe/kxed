use super::conflict::{returning, Clause, MANY_RETURNING};
use super::{tenant_value, TenantScoped};
use crate::seaorm::audit::history::recorded;
use crate::seaorm::lock_version::LockVersion;
use crate::seaorm::AsConnection;
use kxed_core::{AppErr, TenantSource};
use sea_orm::{
    ActiveModelBehavior, ActiveModelTrait, ColumnTrait, DbErr, EntityName, EntityTrait, IdenStatic,
    IntoActiveModel, Iterable, ModelTrait, PrimaryKeyToColumn, QueryFilter, QueryTrait, UpdateMany,
    UpdateResult, Value,
};

type ModelOf<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Model;

/// 新建一行并把租户列写成当前租户，调用方给租户列的赋值被覆盖。
/// 租户在 `before_save` 之后盖章，应用自己的 hook 改不了它；`ActiveModelBehavior` 的其余行为与 `ActiveModel::insert` 相同。
pub async fn insert_in<A>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    model: A,
) -> Result<ModelOf<A>, AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: TenantScoped,
    ModelOf<A>: IntoActiveModel<A>,
{
    let db = db.as_connection();
    let value = tenant_value::<A::Entity>(tenant)?;
    let mut model = ActiveModelBehavior::before_save(model, db, true).await?;
    model.try_set(<A::Entity as TenantScoped>::TENANT, value.clone())?;
    let inserted = <A::Entity as EntityTrait>::insert(model)
        .exec_with_returning(db)
        .await?;
    let inserted = A::after_save(inserted, db, true).await?;
    verified::<A::Entity>(inserted, &value)
}

/// 按主键更新当前租户的一行：语句的 WHERE 带租户条件，SET 把租户列写回当前租户，所以行不会被移到别的租户。
/// 主键不在当前租户内与主键不存在是同一个结果：404 `not_found`。
pub async fn update_in<A>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    model: A,
) -> Result<ModelOf<A>, AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: TenantScoped,
    ModelOf<A>: IntoActiveModel<A>,
{
    let column = <A::Entity as TenantScoped>::TENANT;
    let value = tenant_value::<A::Entity>(tenant)?;
    let recorded = <A::Entity as TenantScoped>::RECORDED;
    recorded!(recorded, db.as_connection(), |db| {
        let mut model = ActiveModelBehavior::before_save(model, db, false).await?;
        model.try_set(column, value.clone())?;
        let updated = <A::Entity as EntityTrait>::update(model)
            .validate()?
            .filter(column.eq(value.clone()))
            .exec(db)
            .await?;
        let updated = A::after_save(updated, db, false).await?;
        verified::<A::Entity>(updated, &value)
    })
}

/// 主键有未赋值的列时按 [`insert_in`] 新建，否则按 [`update_in`] 更新，返回写入后的 `ActiveModel`，与 `ActiveModel::save` 的判定相同。
pub async fn save_in<A>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    model: A,
) -> Result<A, AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: TenantScoped,
    ModelOf<A>: IntoActiveModel<A>,
{
    let mut keys = <<A::Entity as EntityTrait>::PrimaryKey as Iterable>::iter();
    let saved = if keys.any(|key| model.is_not_set(key.into_column())) {
        insert_in(tenant, db, model).await?
    } else {
        update_in(tenant, db, model).await?
    };
    Ok(saved.into_active_model())
}

/// [`crate::seaorm::lock_version::update_checked`] 的租户版本：WHERE 同时带租户与版本条件，SET 把租户列写回当前租户。
/// 行不在当前租户内与版本冲突是同一个结果：409 `database_version_conflict`。`#[tenant]` 加 `#[lock_version]` 实体的 `model.update_checked(&ctx, db)` 就是它。
pub async fn update_checked_in<A>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    model: A,
) -> Result<ModelOf<A>, AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: TenantScoped + LockVersion,
    ModelOf<A>: IntoActiveModel<A>,
{
    let column = <A::Entity as TenantScoped>::TENANT;
    let value = tenant_value::<A::Entity>(tenant)?;
    let pinned = Some((column, value.clone()));
    let recorded = <A::Entity as TenantScoped>::RECORDED;
    recorded!(recorded, db.as_connection(), |db| {
        let updated = crate::seaorm::lock_version::checked(db, model, pinned).await?;
        verified::<A::Entity>(updated, &value)
    })
}

/// 按主键物理删除当前租户的一行，不在当前租户内时 404 `not_found`。
/// `#[audit]` 实体的 `before_delete` 拒绝物理删除，软删除写 `audit::soft_delete(db, Entity::tenant_condition(&ctx)?.add(..))`。
pub async fn delete_in<A>(
    tenant: &impl TenantSource,
    db: &impl AsConnection,
    model: A,
) -> Result<(), AppErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: TenantScoped,
{
    let db = db.as_connection();
    let column = <A::Entity as TenantScoped>::TENANT;
    let value = tenant_value::<A::Entity>(tenant)?;
    let model = ActiveModelBehavior::before_delete(model, db).await?;
    let deleted = <A::Entity as EntityTrait>::delete(model.clone())
        .validate()?
        .filter(column.eq(value))
        .exec(db)
        .await?;
    if deleted.rows_affected == 0 {
        return Err(DbErr::RecordNotFound(A::Entity::default().table_name().to_owned()).into());
    }
    ActiveModelBehavior::after_delete(model, db).await?;
    Ok(())
}

/// 给调用方构造的 `update_many` 加上租户条件，返回只能执行的 [`TenantUpdateMany`]，之后不能再追加赋值。
/// 语句已给租户列赋值时回 500：SeaORM 无法从 `UpdateMany` 删除赋值，放行会把整批行移到别的租户。
pub fn update_many_in<E: TenantScoped>(
    tenant: &impl TenantSource,
    update: UpdateMany<E>,
) -> Result<TenantUpdateMany<E>, AppErr> {
    let name = E::TENANT.as_str();
    let assigned = update
        .as_query()
        .get_values()
        .iter()
        .any(|(assigned, _)| assigned.inner() == name);
    if assigned {
        return Err(AppErr::wiring(format!(
            "update_many_in on {} does not accept an assignment to tenant column {name}",
            E::default().table_name()
        )));
    }
    let update = update.filter(E::tenant_condition(tenant)?);
    Ok(TenantUpdateMany { update })
}

/// `Entity::update_many(&ctx, ..)?` 与 [`update_many_in`] 的返回值：带租户条件、已核对过赋值的语句，只能执行。
#[must_use = "the update is not sent until one of the exec methods is awaited"]
pub struct TenantUpdateMany<E: EntityTrait> {
    update: UpdateMany<E>,
}

impl<E: EntityTrait> TenantUpdateMany<E> {
    pub async fn exec(self, db: &impl AsConnection) -> Result<UpdateResult, AppErr> {
        Ok(self.update.exec(db.as_connection()).await?)
    }

    /// 返回更新后的行；MySQL 与 TiDB 没有 RETURNING，500 `database_backend_unsupported`，不发出语句。
    pub async fn exec_with_returning(
        self,
        db: &impl AsConnection,
    ) -> Result<Vec<E::Model>, AppErr> {
        let db = db.as_connection();
        returning::<E>(db, Clause::Absent, MANY_RETURNING)?;
        Ok(self.update.exec_with_returning(db).await?)
    }
}

/// 触发器、生成列或列默认值可以在语句之外改写租户列，写入后的行不在当前租户里时不能当作成功返回。
fn verified<E: TenantScoped>(model: E::Model, expected: &Value) -> Result<E::Model, AppErr> {
    if model.get(E::TENANT) == *expected {
        return Ok(model);
    }
    Err(AppErr::invariant(format!(
        "a row written to {} left the tenant it was written for",
        E::default().table_name()
    )))
}

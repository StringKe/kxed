//! `#[tenant]` 生成的固有方法的实现：与 SeaORM 同名 builder 相同，只多了租户条件；
//! 插入的 builder 另把租户列写成当前租户，并返回只能执行的包装类型。

use super::{tenant_value, TenantInsert, TenantInsertMany, TenantScoped};
use kxed_core::{AppErr, TenantSource};
use sea_orm::{
    ActiveModelTrait, DeleteMany, EntityTrait, PrimaryKeyTrait, QueryFilter, Select,
    ValidatedDeleteOne, ValidatedUpdateOne,
};

type Key<E> = <<E as EntityTrait>::PrimaryKey as PrimaryKeyTrait>::ValueType;

pub fn find<E: TenantScoped>(tenant: &impl TenantSource) -> Result<Select<E>, AppErr> {
    E::scoped(tenant)
}

pub fn find_by_id<E: TenantScoped>(
    tenant: &impl TenantSource,
    id: Key<E>,
) -> Result<Select<E>, AppErr> {
    Ok(<E as EntityTrait>::find_by_id(id).filter(E::tenant_condition(tenant)?))
}

pub fn delete_many<E: TenantScoped>(tenant: &impl TenantSource) -> Result<DeleteMany<E>, AppErr> {
    Ok(<E as EntityTrait>::delete_many().filter(E::tenant_condition(tenant)?))
}

pub fn delete_by_id<E: TenantScoped>(
    tenant: &impl TenantSource,
    id: Key<E>,
) -> Result<ValidatedDeleteOne<E>, AppErr> {
    let condition = E::tenant_condition(tenant)?;
    Ok(<E as EntityTrait>::delete_by_id(id).filter(condition))
}

pub fn insert<A>(tenant: &impl TenantSource, model: A) -> Result<TenantInsert<A>, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    let condition = <A::Entity as TenantScoped>::tenant_condition(tenant)?;
    let insert = <A::Entity as EntityTrait>::insert(stamped(tenant, model)?);
    Ok(TenantInsert::new(insert, condition))
}

pub fn insert_many<A>(
    tenant: &impl TenantSource,
    models: impl IntoIterator<Item = A>,
) -> Result<TenantInsertMany<A>, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    let condition = <A::Entity as TenantScoped>::tenant_condition(tenant)?;
    let models = models
        .into_iter()
        .map(|model| stamped(tenant, model))
        .collect::<Result<Vec<_>, _>>()?;
    let insert = <A::Entity as EntityTrait>::insert_many(models);
    Ok(TenantInsertMany::new(insert, condition))
}

pub fn update<A>(tenant: &impl TenantSource, model: A) -> Result<ValidatedUpdateOne<A>, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    let condition = <A::Entity as TenantScoped>::tenant_condition(tenant)?;
    let model = stamped(tenant, model)?;
    Ok(<A::Entity as EntityTrait>::update(model)
        .validate()?
        .filter(condition))
}

pub fn delete<A>(
    tenant: &impl TenantSource,
    model: A,
) -> Result<ValidatedDeleteOne<A::Entity>, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    let condition = <A::Entity as TenantScoped>::tenant_condition(tenant)?;
    Ok(<A::Entity as EntityTrait>::delete(model)
        .validate()?
        .filter(condition))
}

fn stamped<A>(tenant: &impl TenantSource, mut model: A) -> Result<A, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    let value = tenant_value::<A::Entity>(tenant)?;
    model.try_set(<A::Entity as TenantScoped>::TENANT, value)?;
    Ok(model)
}

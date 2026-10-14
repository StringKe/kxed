//! `#[tenant]` 生成的固有方法的实现：与 SeaORM 同名 builder 相同，只多了租户条件，写入的 builder 另把租户列写成当前租户。

use super::{tenant_value, TenantScoped};
use kxed_core::{AppErr, TenantSource};
use sea_orm::{
    ActiveModelTrait, DeleteMany, EntityTrait, Insert, InsertMany, PrimaryKeyTrait, QueryFilter,
    Select, ValidatedDeleteOne, ValidatedUpdateOne,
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

pub fn insert<A>(tenant: &impl TenantSource, model: A) -> Result<Insert<A>, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    Ok(<A::Entity as EntityTrait>::insert(stamped(tenant, model)?))
}

pub fn insert_many<A>(
    tenant: &impl TenantSource,
    models: impl IntoIterator<Item = A>,
) -> Result<InsertMany<A>, AppErr>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    let models = models
        .into_iter()
        .map(|model| stamped(tenant, model))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(<A::Entity as EntityTrait>::insert_many(models))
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

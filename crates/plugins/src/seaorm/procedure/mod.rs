//! procedure 的 seaorm 部分：`Found<E>` 按 input 的 `id` 绑定记录（列表权限投影经 `bind_many` 一次 `WHERE pk IN (..)` 取回），`ListSpec` 声明列表允许的排序、搜索与筛选列。

mod list;
#[cfg(test)]
mod tests;

pub use list::{AppCtxList, FilterColumnSpec, FilterSpecKind, ListSpec};

use crate::seaorm::AppCtxDatabase;
use crate::seaorm::found::{DatabaseConnectionName, Found, FoundOf, Key, RouteBinding};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_runtime::procedure::ProcedureBind;
use sea_orm::sea_query::{IntoValueTuple, ValueTuple};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, Iterable, ModelTrait, PrimaryKeyToColumn,
    QueryFilter,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;

impl<E> ProcedureBind for Found<E>
where
    E: RouteBinding,
    E::Model: Send + Sync,
    Key<E>: Serialize + DeserializeOwned + utoipa::PartialSchema + Send + Sync + 'static,
{
    type Key = Key<E>;
    type Resource = E::Model;

    async fn bind(ctx: &AppCtx, key: Key<E>) -> Result<Self, AppErr> {
        let db = E::binding_connection(ctx)?;
        bind_one::<E>(ctx, &db, key).await.map(Found)
    }

    fn resource(&self) -> &E::Model {
        &self.0
    }

    async fn bind_many(ctx: &AppCtx, keys: Vec<Key<E>>) -> Result<Vec<Option<Self>>, AppErr> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let db = E::binding_connection(ctx)?;
        bind_many_with::<E>(ctx, &db, keys)
            .await
            .map(|rows| rows.into_iter().map(|row| row.map(Found)).collect())
    }
}

impl<E, C> ProcedureBind for FoundOf<E, C>
where
    E: RouteBinding,
    C: DatabaseConnectionName,
    E::Model: Send + Sync,
    Key<E>: Serialize + DeserializeOwned + utoipa::PartialSchema + Send + Sync + 'static,
{
    type Key = Key<E>;
    type Resource = E::Model;

    async fn bind(ctx: &AppCtx, key: Key<E>) -> Result<Self, AppErr> {
        let db = ctx.db_of(C::NAME)?;
        bind_one::<E>(ctx, &db, key).await.map(FoundOf::new)
    }

    fn resource(&self) -> &E::Model {
        &self.0
    }

    async fn bind_many(ctx: &AppCtx, keys: Vec<Key<E>>) -> Result<Vec<Option<Self>>, AppErr> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let db = ctx.db_of(C::NAME)?;
        bind_many_with::<E>(ctx, &db, keys)
            .await
            .map(|rows| rows.into_iter().map(|row| row.map(FoundOf::new)).collect())
    }
}

async fn bind_one<E>(ctx: &AppCtx, db: &DatabaseConnection, key: Key<E>) -> Result<E::Model, AppErr>
where
    E: RouteBinding,
{
    E::binding_query(ctx, key)?
        .one(db)
        .await?
        .ok_or_else(AppErr::not_found)
}

async fn bind_many_with<E>(
    ctx: &AppCtx,
    db: &Arc<DatabaseConnection>,
    keys: Vec<Key<E>>,
) -> Result<Vec<Option<E::Model>>, AppErr>
where
    E: RouteBinding,
    E::Model: Send + Sync,
    Key<E>: Serialize + DeserializeOwned + utoipa::PartialSchema + Send + Sync + 'static,
{
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let single_pk = {
        let mut pk_iter = E::PrimaryKey::iter();
        match (pk_iter.next(), pk_iter.next()) {
            (Some(pk), None) if E::BATCH_BIND && keys.len() > 1 => Some(pk.into_column()),
            _ => None,
        }
    };
    let Some(column) = single_pk else {
        return bind_sequentially::<E>(ctx, db, keys).await;
    };
    let raw_json: Vec<serde_json::Value> = keys
        .iter()
        .map(|key| serde_json::to_value(key).unwrap_or(serde_json::Value::Null))
        .collect();
    let mut values = Vec::with_capacity(keys.len());
    let mut has_duplicates = false;
    for key in keys {
        match key.into_value_tuple() {
            ValueTuple::One(val) => {
                if values.contains(&val) {
                    has_duplicates = true;
                }
                values.push(val);
            }
            _ => return bind_from_json::<E>(ctx, db, raw_json).await,
        }
    }
    if has_duplicates {
        return bind_from_json::<E>(ctx, db, raw_json).await;
    }
    let mut models = E::list_query(ctx)?
        .filter(column.is_in(values.clone()))
        .all(&**db)
        .await?;
    let ordered = values
        .into_iter()
        .map(|expected| {
            models
                .iter()
                .position(|model| model.get(column) == expected)
                .map(|idx| models.swap_remove(idx))
        })
        .collect();
    Ok(ordered)
}

async fn bind_sequentially<E>(
    ctx: &AppCtx,
    db: &DatabaseConnection,
    keys: Vec<Key<E>>,
) -> Result<Vec<Option<E::Model>>, AppErr>
where
    E: RouteBinding,
    E::Model: Send + Sync,
{
    let mut rows = Vec::with_capacity(keys.len());
    for key in keys {
        match bind_one::<E>(ctx, db, key).await {
            Ok(row) => rows.push(Some(row)),
            Err(error) if error.status() == StatusCode::NOT_FOUND => rows.push(None),
            Err(error) => return Err(error),
        }
    }
    Ok(rows)
}

async fn bind_from_json<E>(
    ctx: &AppCtx,
    db: &DatabaseConnection,
    raw_keys: Vec<serde_json::Value>,
) -> Result<Vec<Option<E::Model>>, AppErr>
where
    E: RouteBinding,
    E::Model: Send + Sync,
    Key<E>: DeserializeOwned,
{
    let mut keys = Vec::with_capacity(raw_keys.len());
    for raw in raw_keys {
        let key: Key<E> = serde_json::from_value(raw).map_err(|error| {
            AppErr::new(StatusCode::BAD_REQUEST, error.to_string()).with_code("invalid_json")
        })?;
        keys.push(key);
    }
    bind_sequentially::<E>(ctx, db, keys).await
}

impl<E: EntityTrait> std::ops::Deref for Found<E> {
    type Target = E::Model;

    fn deref(&self) -> &E::Model {
        &self.0
    }
}

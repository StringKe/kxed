//! 路由模型绑定：handler 参数写 `Found(note): Found<note::Entity>`，按路径参数作主键取一行，查不到 404。

use crate::seaorm::audit::Audited;
use crate::seaorm::AppCtxDatabase;
use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use kxed_core::{AppCtx, AppErr, StatusCode};
use sea_orm::{ColumnTrait, EntityTrait, PrimaryKeyTrait, QueryFilter, Select};
use std::any::type_name;
use std::str::FromStr;

pub type Key<E> = <<E as EntityTrait>::PrimaryKey as PrimaryKeyTrait>::ValueType;
type BindingQuery<E> = fn(&AppCtx, Key<E>) -> Result<Select<E>, AppErr>;

/// 允许经 [`Found`] 按主键绑定的实体。普通实体写 `impl RouteBinding for Entity {}` 开启；`#[tenant]` 与 `#[audit]` 实体由宏实现，手写会冲突、编译不过：租户实体只取当前租户的行，审计实体排除软删除行，要取到软删除行改用 [`FoundWithTrashed`]。
/// 绑定不做授权，也不按父资源约束：`/teams/{team}/notes/{note}` 在 handler 里核对父键，不符返回 `AppErr::not_found()`，或取到后 `ctx.authorize`。
pub trait RouteBinding: EntityTrait {
    /// 主键所在的路径参数名。路由里有这个参数就取它；否则路由只有一个参数时取唯一参数，多个参数时 500 `invalid_path`，不猜取哪一个。
    /// 宏实现的实体写 `#[tenant(param = "note")]` 或 `#[audit(param = "note")]`。
    const PARAM: Option<&'static str> = None;

    /// 单列主键实体在 `Found<E>::bind_many` 中是否用 `Self::list_query(ctx)` 加 `WHERE pk IN (..)` 一次取回；默认 `false` 逐条走 `binding_query`，宏实现及过滤范围与 `binding_query` 一致的手写实现才设为 `true`。
    const BATCH_BIND: bool = false;

    /// [`Found`] 的查询。只拿到 ctx 与主键，用于按当前用户或租户收窄，拿不到其他路径参数。
    fn binding_query(ctx: &AppCtx, id: Key<Self>) -> Result<Select<Self>, AppErr> {
        Self::binding_query_with_trashed(ctx, id)
    }

    /// [`FoundWithTrashed`] 的查询，含软删除行。
    fn binding_query_with_trashed(_ctx: &AppCtx, id: Key<Self>) -> Result<Select<Self>, AppErr> {
        Ok(<Self as EntityTrait>::find_by_id(id))
    }

    /// `ListSpec` 列表的基准查询：租户实体只取当前租户的行，审计实体排除软删除行。
    fn list_query(ctx: &AppCtx) -> Result<Select<Self>, AppErr> {
        Self::list_query_with_trashed(ctx)
    }

    /// 回收站列表的基准查询：含软删除行，保持租户收窄。
    fn list_query_with_trashed(_ctx: &AppCtx) -> Result<Select<Self>, AppErr> {
        Ok(<Self as EntityTrait>::find())
    }
}

/// 按路径参数绑定的实体行，参数的选取见 [`RouteBinding::PARAM`]。
/// 主键解析失败 400 `invalid_path`，路由与 `PARAM` 对不上 500 `invalid_path`，行不存在 404 `not_found`，没有安装 `SeaOrmPlugin` 500 `state_not_registered`，库不可用按 `DbErr` 的分类返回 503。
#[derive(Debug)]
pub struct Found<E: EntityTrait>(pub E::Model);

/// 与 [`Found`] 相同，但 `#[audit]` 实体的软删除行也能取到，用于恢复与查看已删除记录。
#[derive(Debug)]
pub struct FoundWithTrashed<E: EntityTrait>(pub E::Model);

impl<S, E> FromRequestParts<S> for Found<E>
where
    S: Send + Sync,
    E: RouteBinding,
    Key<E>: FromStr + Send,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppErr> {
        bind::<E, S>(parts, state, E::binding_query).await.map(Self)
    }
}

impl<S, E> FromRequestParts<S> for FoundWithTrashed<E>
where
    S: Send + Sync,
    E: RouteBinding + Audited,
    Key<E>: FromStr + Send,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppErr> {
        bind::<E, S>(parts, state, E::binding_query_with_trashed)
            .await
            .map(Self)
    }
}

/// 宏生成的审计实体 `binding_query` 用它排除软删除行。
#[doc(hidden)]
pub fn without_trashed<E: Audited>(query: Select<E>) -> Select<E> {
    query.filter(E::COLUMNS.deleted_at.is_null())
}

async fn bind<E, S>(
    parts: &mut Parts,
    state: &S,
    query: BindingQuery<E>,
) -> Result<E::Model, AppErr>
where
    E: RouteBinding,
    S: Send + Sync,
    Key<E>: FromStr + Send,
{
    let id = route_key::<E, S>(parts, state).await?;
    let ctx = AppCtx::from_extensions(&parts.extensions)?;
    let db = ctx.db()?;
    query(&ctx, id)?
        .one(&*db)
        .await?
        .ok_or_else(AppErr::not_found)
}

async fn route_key<E, S>(parts: &mut Parts, state: &S) -> Result<Key<E>, AppErr>
where
    E: RouteBinding,
    S: Send + Sync,
    Key<E>: FromStr,
{
    let params = RawPathParams::from_request_parts(parts, state)
        .await
        .map_err(|rejection| path_error(rejection.status(), rejection.body_text()))?;
    let named = E::PARAM.and_then(|name| {
        params
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    });
    let raw = match named {
        Some(value) => value,
        None => {
            let mut values = params.iter().map(|(_, value)| value);
            match (values.next(), values.next(), E::PARAM) {
                (Some(value), None, _) => value,
                (None, _, _) => {
                    return Err(route_error(format!(
                        "{} is bound on a route without path parameters",
                        type_name::<E>()
                    )))
                }
                (Some(_), Some(_), Some(name)) => {
                    return Err(route_error(format!(
                        "RouteBinding::PARAM of {} names `{name}`, which is not a parameter of this route",
                        type_name::<E>()
                    )))
                }
                (Some(_), Some(_), None) => {
                    return Err(route_error(format!(
                        "{} is bound on a route with several path parameters; name one with `const PARAM` on its RouteBinding, or `param = \"..\"` on #[tenant] or #[audit]",
                        type_name::<E>()
                    )))
                }
            }
        }
    };
    raw.parse().map_err(|_| {
        AppErr::new(
            StatusCode::BAD_REQUEST,
            "the path parameter is not a valid key",
        )
        .with_code("invalid_path")
    })
}

#[track_caller]
fn route_error(message: String) -> AppErr {
    AppErr::wiring(message).with_code("invalid_path")
}

fn path_error(status: StatusCode, message: String) -> AppErr {
    if status.is_server_error() {
        route_error(message)
    } else {
        AppErr::new(status, message).with_code("invalid_path")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{CallFailure, FailureClass};

    #[test]
    fn a_route_mismatch_is_settled_and_a_bad_key_stays_a_client_error() {
        let route = path_error(StatusCode::INTERNAL_SERVER_ERROR, "no params".to_owned());
        assert_eq!(route.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(route.class(), FailureClass::Settled);
        assert!(!route.may_have_executed());
        assert_eq!(route.code(), Some("invalid_path"));

        let client = path_error(StatusCode::BAD_REQUEST, "bad key".to_owned());
        assert_eq!(client.status(), StatusCode::BAD_REQUEST);
    }
}

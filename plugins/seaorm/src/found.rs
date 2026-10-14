//! 路由模型绑定：handler 参数写 `Found(note): Found<note::Entity>`，按路径里最后一个参数作主键取一行，查不到 404。

use crate::AppCtxDatabase;
use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use kxed_core::{AppCtx, AppErr, StatusCode};
use sea_orm::{EntityTrait, PrimaryKeyTrait, Select};
use std::str::FromStr;

type Key<E> = <<E as EntityTrait>::PrimaryKey as PrimaryKeyTrait>::ValueType;

/// 允许经 [`Found`] 按主键绑定的实体。普通实体写 `impl RouteBinding for Entity {}` 开启；`#[tenant]` 实体由宏实现，
/// 查询带当前租户条件，别的租户的主键与不存在一样是 404；手写会与宏的实现冲突，编译不过，绕不开租户条件。
/// 软删除的行照样取到，与 `find_by_id` 相同；要按 404 处理时覆写 [`RouteBinding::binding_query`] 加上过滤条件。
pub trait RouteBinding: EntityTrait {
    fn binding_query(_ctx: &AppCtx, id: Key<Self>) -> Result<Select<Self>, AppErr> {
        Ok(<Self as EntityTrait>::find_by_id(id))
    }
}

/// 按路径参数绑定的实体行；路由有多个参数时取最后一个，例如 `/teams/{team}/notes/{note}` 里的 `note`。
/// 主键解析失败 400 `invalid_path`，行不存在 404 `not_found`，没有安装 `SeaOrmPlugin` 500 `state_missing`，库不可用按 `DbErr` 的分类返回 503。
#[derive(Debug)]
pub struct Found<E: EntityTrait>(pub E::Model);

impl<S, E> FromRequestParts<S> for Found<E>
where
    S: Send + Sync,
    E: RouteBinding,
    Key<E>: FromStr + Send,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppErr> {
        let id = route_key::<E, S>(parts, state).await?;
        let ctx = AppCtx::from_extensions(&parts.extensions)?;
        let db = ctx.db()?;
        let query = E::binding_query(&ctx, id)?;
        query
            .one(&*db)
            .await?
            .map(Self)
            .ok_or_else(AppErr::not_found)
    }
}

async fn route_key<E, S>(parts: &mut Parts, state: &S) -> Result<Key<E>, AppErr>
where
    E: EntityTrait,
    S: Send + Sync,
    Key<E>: FromStr,
{
    let params = RawPathParams::from_request_parts(parts, state)
        .await
        .map_err(|rejection| path_error(rejection.status(), rejection.body_text()))?;
    let raw = params
        .iter()
        .last()
        .map(|(_, value)| value)
        .ok_or_else(|| {
            AppErr::internal("Found<E> is used on a route without path parameters")
                .with_code("invalid_path")
        })?;
    raw.parse().map_err(|_| {
        AppErr::new(
            StatusCode::BAD_REQUEST,
            "the path parameter is not a valid key",
        )
        .with_code("invalid_path")
    })
}

fn path_error(status: StatusCode, message: String) -> AppErr {
    if status.is_server_error() {
        AppErr::internal(message).with_code("invalid_path")
    } else {
        AppErr::new(status, message).with_code("invalid_path")
    }
}

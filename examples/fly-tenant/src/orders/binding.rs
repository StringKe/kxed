//! procedure 的 `Found` 与 `ctx.list` 取订单的范围：租户只取自调用身份，别的租户的行对任何人都不存在。
//! 列表只含未删除的行；回收站只含已删除的行，范围与改删订单的 `row_rule` 相同。

use super::entity::{Column, Entity};
use super::store::row_rule;
use crate::i18n::MESSAGES;
use kxed::plugins::livecell::sdui::Language;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Select};
use kxed::plugins::seaorm::RouteBinding;
use kxed::prelude::*;
use std::future::Future;

tokio::task_local! {
    static SHIPPED_FILTER: Option<bool>;
}

pub(super) async fn with_shipped_filter<F: Future>(shipped: Option<bool>, work: F) -> F::Output {
    SHIPPED_FILTER.scope(shipped, work).await
}

fn apply_shipped(query: Select<Entity>) -> Select<Entity> {
    match SHIPPED_FILTER.try_with(|shipped| *shipped).ok().flatten() {
        Some(true) => query.filter(Column::ShippedAt.is_not_null()),
        Some(false) => query.filter(Column::ShippedAt.is_null()),
        None => query,
    }
}

fn tenant(ctx: &AppCtx) -> Result<Select<Entity>, AppErr> {
    let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    let tenant = identity.tenant().ok_or_else(AppErr::forbidden)?;
    Ok(Entity::find().filter(Column::TenantId.eq(tenant)))
}

impl RouteBinding for Entity {
    /// 回收站里的行也能绑定：恢复要用它，改与删在函数体里再核对它没被删除。
    /// 订单 ID 由自增主键从 1 起分配：0 与负数不是哪张单，而是链接本身无效，结果页说「请求无效」而不是「不存在」。
    fn binding_query(ctx: &AppCtx, id: i64) -> Result<Select<Self>, AppErr> {
        if id < 1 {
            let message = MESSAGES.text(&Language::default(), "order-id-invalid");
            return Err(AppErr::unprocessable(message).with_code("order_id_invalid"));
        }
        Ok(tenant(ctx)?.filter(Column::Id.eq(id)))
    }

    fn binding_query_with_trashed(ctx: &AppCtx, id: i64) -> Result<Select<Self>, AppErr> {
        Self::binding_query(ctx, id)
    }

    fn list_query(ctx: &AppCtx) -> Result<Select<Self>, AppErr> {
        Ok(apply_shipped(tenant(ctx)?)
            .filter(Column::DeletedAt.is_null())
            .order_by_asc(Column::Id))
    }

    fn list_query_with_trashed(ctx: &AppCtx) -> Result<Select<Self>, AppErr> {
        let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
        let user = identity
            .subject()
            .parse::<i64>()
            .map_err(|_| AppErr::forbidden())?;
        Ok(apply_shipped(tenant(ctx)?)
            .filter(Column::DeletedAt.is_not_null())
            .filter(row_rule(user))
            .order_by_asc(Column::Id))
    }
}

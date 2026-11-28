//! 发货台用到的三个 procedure：发货是 `internal`，只有服务端组件经 `Action::run` 调用，`/_rpc` 与生成的客户端里没有它；
//! 批量取消对每一张单调用 `orders.delete`，每张照样判 `OrderPolicy` 的 `delete`；订单变化经 `orders.feed` 推给本租户的发货台。

use super::{announce, topic, OrderChanged};
use crate::orders::entity::{self as order, Column};
use crate::orders::procedures::{delete_order, live};
use kxed::plugins::livecell::AppCtxLivecell;
use kxed::plugins::seaorm::audit;
use kxed::plugins::seaorm::sea_orm::sea_query::Expr;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use kxed::plugins::seaorm::{AppCtxDatabase, Found};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct CancelOrders {
    #[garde(length(min = 1, max = 100))]
    pub ids: Vec<i64>,
}

/// 已发货的单再发一次是 409 `order_shipped`；条件写入只改仍未发货、未删除的行，并发的两次发货只有一次成功。
/// Livecell 页面按网络客户端处理，`internal` 的 procedure 对它不可见，所以发货与取消一样对外登记，靠 role 与 policy 判定。
#[mutation(name = "orders.ship", role = ["admin", "member"], can = "ship")]
pub(in crate::orders) async fn ship_order(
    ctx: &AppCtx,
    found: Found<order::Entity>,
) -> Result<(), AppErr> {
    live(&found)?;
    let shipped = order::Entity::update_many()
        .col_expr(Column::ShippedAt, Expr::value(audit::now()))
        .filter(Column::Id.eq(found.id))
        .filter(Column::TenantId.eq(found.tenant_id.as_str()))
        .filter(Column::ShippedAt.is_null())
        .filter(Column::DeletedAt.is_null())
        .exec(ctx.db()?.as_ref())
        .await?;
    if shipped.rows_affected == 0 {
        return Err(AppErr::conflict("the order has shipped").with_code("order_shipped"));
    }
    announce(ctx, &found.tenant_id).await;
    Ok(())
}

/// 一张被拒就停在那里，前面已取消的单不回滚，页面重新取数后看到真实结果。
#[mutation(name = "orders.cancel", role = ["admin", "member"])]
pub(in crate::orders) async fn cancel_orders(
    ctx: &AppCtx,
    input: CancelOrders,
) -> Result<u32, AppErr> {
    let tenant = tenant(ctx)?;
    for id in &input.ids {
        ctx.call(delete_order, Id::new(*id)).await?;
    }
    announce(ctx, &tenant).await;
    Ok(input.ids.len() as u32)
}

/// 本租户的订单有变化时推一项；topic 广播覆盖全部进程，发货台在任一进程都能收到。
/// 发货台读得慢、缓冲丢过变化时流以 `topic_lagged` 结束，页面重新订阅并重新取数。
#[subscription(name = "orders.feed", role = ["admin", "member"])]
pub(in crate::orders) async fn order_feed(ctx: &AppCtx) -> Result<Streamed<OrderChanged>, AppErr> {
    let changes = ctx.subscribe_topic(&topic(&tenant(ctx)?))?;
    Ok(Streamed::new(changes.into_events::<OrderChanged>()))
}

/// procedure 的 role 已按调用身份当前租户的成员角色判过，租户直接取自这个身份。
fn tenant(ctx: &AppCtx) -> Result<String, AppErr> {
    let viewer = ctx.viewer()?;
    viewer
        .tenant()
        .map(str::to_owned)
        .ok_or_else(AppErr::forbidden)
}

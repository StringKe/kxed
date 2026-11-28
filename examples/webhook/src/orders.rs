//! 业务事件到投递：发货路由发布 `OrderShipped`，订阅者提交一条 `DeliverWebhook`；同一订单重复发货只投递一次。

use crate::delivery::{DeliverWebhook, DeliveryConfig};
use kxed::prelude::*;

#[event]
pub(crate) struct OrderShipped {
    pub(crate) order: u64,
}

/// 提交带 `.key(..)`：同一订单的重复事件拿到第一次接纳的 Task，投递键也随之不变。
#[on(OrderShipped)]
async fn queue_webhook(ctx: &AppCtx, event: OrderShipped) -> Result<(), AppErr> {
    let delivery = ctx.config::<DeliveryConfig>()?;
    ctx.submit(DeliverWebhook { order: event.order })
        .key(format!("order-shipped-{}", event.order))
        .retry(delivery.retry())
        .await?;
    Ok(())
}

pub(crate) async fn ship(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.emit(OrderShipped { order }).await?;
    Ok(StatusCode::ACCEPTED)
}

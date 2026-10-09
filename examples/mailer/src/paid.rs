//! 首选写法：付款后发布 durable Event，`#[on(OrderPaid, durable)]` 订阅发回执。订阅自带指数退避重试与死信，
//! 失败分类与 `send_receipt` 的状态码一致；`Message-ID` 取本次投递的稳定键，重试与带 key 的重发都相同。

use crate::access;
use crate::mail::{send_receipt, Mailer};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::IdempotencyKey;

#[event]
pub(crate) struct OrderPaid {
    pub(crate) customer: String,
    pub(crate) order_id: u64,
    pub(crate) email: String,
}

#[on(OrderPaid, durable)]
async fn mail_paid_receipt(ctx: &AppCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let Some(delivery) = ctx.durable_delivery_key() else {
        return Err(AppErr::internal(
            "durable subscriber ran without a delivery key",
        ));
    };
    let message_id = format!("<receipt-{}@example.com>", delivery.as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}

/// 同一用户对同一订单的重发（包括 `CommitUnknown` 之后）不再投递；键里带请求者的理由与 `queue_receipt` 相同。
pub(crate) async fn order_paid(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    let (customer, email) = access::requester(&ctx)?;
    let key = IdempotencyKey::new(format!("order:{customer}:{order}"))?;
    let event = OrderPaid {
        customer,
        order_id: order,
        email,
    };
    ctx.emit_durable_with_key(key, event).await?;
    Ok(StatusCode::ACCEPTED)
}

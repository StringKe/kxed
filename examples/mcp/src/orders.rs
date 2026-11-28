//! 业务契约：`order_status` 标为 `#[query(get = "/orders/{order}")]`，HTTP、`/_rpc` 与 MCP tool 共用同一份实现，订单只对下单人可见。

use kxed::prelude::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Order {
    pub(crate) id: u64,
    pub(crate) customer: String,
    pub(crate) status: String,
    pub(crate) total_cents: u64,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct OrderLookup {
    /// Order number
    pub(crate) order: u64,
}

pub(crate) struct Orders {
    by_id: BTreeMap<u64, Order>,
}

impl Orders {
    /// 演示数据：用户 1 有订单 42 与 43，用户 2 有订单 44。
    pub(crate) fn demo() -> Self {
        let rows = [
            (42, "1", "shipped", 1_250),
            (43, "1", "paid", 8_000),
            (44, "2", "paid", 3_100),
        ];
        let by_id = rows
            .into_iter()
            .map(|(id, customer, status, total_cents)| {
                let order = Order {
                    id,
                    customer: customer.to_owned(),
                    status: status.to_owned(),
                    total_cents,
                };
                (id, order)
            })
            .collect();
        Self { by_id }
    }

    /// 别人的订单与不存在的订单回同一个 404，调用方看不出订单号是否存在。
    pub(crate) fn find(&self, customer: &str, id: u64) -> Result<Order, AppErr> {
        self.by_id
            .get(&id)
            .filter(|order| order.customer == customer)
            .cloned()
            .ok_or_else(|| {
                AppErr::new(StatusCode::NOT_FOUND, format!("order {id} not found"))
                    .with_code("order_missing")
            })
    }
}

/// Look up one of the caller's orders by its number
#[query(name = "order_status", get = "/orders/{order}")]
pub(crate) async fn order_status(ctx: &AppCtx, input: OrderLookup) -> Result<Order, AppErr> {
    let customer = ctx.require_identity().await?;
    ctx.require_state::<Orders>()?
        .find(customer.subject(), input.order)
}

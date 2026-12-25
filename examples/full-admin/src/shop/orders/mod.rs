//! 订单与状态流转：待付款 -> 已付款 -> 已发货 -> 已完成，待付款与已付款可以取消。
//! 每次流转写一条操作记录；发货另写物流轨迹，取消把已扣的库存退回。

mod place;
mod signal;
mod transitions;

pub use signal::TOPIC;

use super::entity::{customer, order, order_event, order_line};
use super::{Shop, clock, iso, iso_opt, yuan};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::audit::DateTimeUtc;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use kxed::serde_json::{Value, json};
use std::collections::BTreeMap;

pub const STATUSES: [(&str, &str); 5] = [
    ("pending", "待付款"),
    ("paid", "已付款"),
    ("shipped", "已发货"),
    ("completed", "已完成"),
    ("cancelled", "已取消"),
];

pub const CARRIERS: [&str; 4] = ["顺丰速运", "中通快递", "圆通速递", "京东物流"];

pub fn status_label(status: &str) -> &'static str {
    STATUSES
        .iter()
        .find(|(key, _)| *key == status)
        .map_or("未知", |(_, label)| label)
}

/// 应付金额，分。
pub fn payable(order: &order::Model) -> i64 {
    order.goods_amount + order.shipping_fee
}

fn summary(order: &order::Model, customers: &BTreeMap<i64, String>, items: i64) -> Value {
    json!({
        "id": order.id,
        "number": order.number,
        "customer_id": order.customer_id,
        "customer": customers.get(&order.customer_id).cloned().unwrap_or_default(),
        "status": order.status,
        "status_label": status_label(&order.status),
        "goods_amount": yuan(order.goods_amount),
        "shipping_fee": yuan(order.shipping_fee),
        "total": yuan(payable(order)),
        "items": items,
        "receiver": order.receiver,
        "phone": order.phone,
        "address": order.address,
        "carrier": order.carrier,
        "tracking_no": order.tracking_no,
        "note": order.note,
        "placed_at": iso(&order.placed_at),
        "placed_on": clock::ymd(clock::day(&order.placed_at)),
        "paid_at": iso_opt(&order.paid_at),
        "shipped_at": iso_opt(&order.shipped_at),
        "completed_at": iso_opt(&order.completed_at),
        "cancelled_at": iso_opt(&order.cancelled_at),
    })
}

fn line(line: &order_line::Model) -> Value {
    json!({
        "id": line.id,
        "product_id": line.product_id,
        "sku_id": line.sku_id,
        "product_name": line.product_name,
        "spec": line.spec,
        "unit_price": yuan(line.unit_price),
        "quantity": line.quantity,
        "subtotal": yuan(line.unit_price * line.quantity),
    })
}

fn event(event: &order_event::Model) -> Value {
    json!({"title": event.title, "detail": event.detail, "actor": event.actor, "at": iso(&event.at)})
}

/// 代客下单的一行：规格与数量。
#[derive(Debug, Clone)]
pub struct OrderItem {
    pub sku_id: i64,
    pub quantity: i64,
}

pub struct NewOrder {
    pub customer_id: i64,
    pub receiver: String,
    pub phone: String,
    pub address: String,
    pub note: String,
    pub items: Vec<OrderItem>,
}

impl Shop {
    pub async fn customer_names(&self) -> Result<BTreeMap<i64, String>, ResourceError> {
        let customers = customer::Entity::find().all(self.db()).await?;
        Ok(customers
            .into_iter()
            .map(|customer| (customer.id, customer.name))
            .collect())
    }

    pub async fn order_rows(&self) -> Result<Vec<Value>, ResourceError> {
        let customers = self.customer_names().await?;
        let orders = order::Entity::find()
            .order_by_desc(order::Column::PlacedAt)
            .all(self.db())
            .await?;
        let mut items: BTreeMap<i64, i64> = BTreeMap::new();
        for line in order_line::Entity::find().all(self.db()).await? {
            *items.entry(line.order_id).or_default() += line.quantity;
        }
        Ok(orders
            .iter()
            .map(|order| {
                summary(
                    order,
                    &customers,
                    items.get(&order.id).copied().unwrap_or(0),
                )
            })
            .collect())
    }

    pub async fn order(&self, id: i64) -> Result<Option<Value>, ResourceError> {
        let Some(model) = order::Entity::find_by_id(id).one(self.db()).await? else {
            return Ok(None);
        };
        let customers = self.customer_names().await?;
        let lines = order_line::Entity::find()
            .filter(order_line::Column::OrderId.eq(id))
            .all(self.db())
            .await?;
        let events = order_event::Entity::find()
            .filter(order_event::Column::OrderId.eq(id))
            .order_by_desc(order_event::Column::At)
            .order_by_desc(order_event::Column::Id)
            .all(self.db())
            .await?;
        let items = lines.iter().map(|line| line.quantity).sum();
        let mut record = summary(&model, &customers, items);
        record["lines"] = lines.iter().map(line).collect();
        record["logistics"] = events
            .iter()
            .filter(|e| e.kind == "logistics")
            .map(event)
            .collect();
        record["operations"] = events
            .iter()
            .filter(|e| e.kind == "operation")
            .map(event)
            .collect();
        Ok(Some(record))
    }
}

pub(super) async fn record(
    db: &impl ConnectionTrait,
    order: i64,
    kind: &str,
    title: &str,
    detail: &str,
    actor: &str,
    at: DateTimeUtc,
) -> Result<(), ResourceError> {
    order_event::ActiveModel {
        order_id: Set(order),
        kind: Set(kind.to_owned()),
        title: Set(title.to_owned()),
        detail: Set(detail.to_owned()),
        actor: Set(actor.to_owned()),
        at: Set(at),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}

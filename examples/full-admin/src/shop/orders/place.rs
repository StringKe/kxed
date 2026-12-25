//! 代客下单：按当前售价生成订单与明细，同时扣库存。

use super::{NewOrder, record};
use crate::shop::entity::{order, order_line, product, sku};
use crate::shop::stock::Movement;
use crate::shop::{Shop, clock, now};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait, PaginatorTrait, TransactionTrait,
};

impl Shop {
    /// 代客下单：按当前售价生成明细，库存不足时整单不写入并指出哪个规格不够。下单即视为已付款，同时扣库存。
    pub async fn place(
        &self,
        order: &NewOrder,
        actor: &str,
    ) -> Result<(i64, String), ResourceError> {
        if order.items.is_empty() {
            return Err(ResourceError::invalid("至少添加一件商品").on_field("items"));
        }
        let at = now();
        let txn = self.db().begin().await?;
        let mut goods = 0;
        let mut lines = Vec::new();
        for item in &order.items {
            let Some(found) = sku::Entity::find_by_id(item.sku_id).one(&txn).await? else {
                return Err(ResourceError::invalid("所选规格已不存在").on_field("items"));
            };
            if item.quantity <= 0 {
                return Err(ResourceError::invalid("数量至少为 1").on_field("items"));
            }
            if found.stock < item.quantity {
                return Err(ResourceError::conflict(format!(
                    "{} 库存只剩 {} 件",
                    found.code, found.stock
                )));
            }
            goods += found.price * item.quantity;
            lines.push((found, item.quantity));
        }
        let settings = self.settings().await?;
        let fee = if goods >= settings.free_shipping_from {
            0
        } else {
            settings.shipping_fee
        };
        let count = order::Entity::find().count(&txn).await? + 1;
        let number = format!("SO{}{:04}", clock::compact(&at), count);
        let created = order::ActiveModel {
            number: Set(number.clone()),
            customer_id: Set(order.customer_id),
            status: Set("paid".to_owned()),
            goods_amount: Set(goods),
            shipping_fee: Set(fee),
            receiver: Set(order.receiver.clone()),
            phone: Set(order.phone.clone()),
            address: Set(order.address.clone()),
            note: Set(order.note.clone()),
            placed_at: Set(at),
            paid_at: Set(Some(at)),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        for (found, quantity) in lines {
            let name = product::Entity::find_by_id(found.product_id)
                .one(&txn)
                .await?
                .map(|p| p.name)
                .unwrap_or_default();
            order_line::ActiveModel {
                order_id: Set(created.id),
                product_id: Set(found.product_id),
                sku_id: Set(found.id),
                product_name: Set(name),
                spec: Set(found.spec.clone()),
                unit_price: Set(found.price),
                quantity: Set(quantity),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
            let movement = Movement::outbound(found.id, quantity, "订单出库", &number, actor);
            self.apply_move(&txn, &movement, at).await?;
        }
        record(
            &txn,
            created.id,
            "operation",
            "代客下单",
            "后台下单并确认收款",
            actor,
            at,
        )
        .await?;
        txn.commit().await?;
        self.orders_changed().await;
        Ok((created.id, number))
    }
}

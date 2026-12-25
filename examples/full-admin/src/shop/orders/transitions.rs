//! 订单状态流转：发货、确认完成与取消，条件写在 UPDATE 里防并发重复流转。

use super::{CARRIERS, record};
use crate::shop::entity::{order, order_line};
use crate::shop::stock::Movement;
use crate::shop::{Shop, now};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{
    ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, TransactionTrait,
};

impl Shop {
    /// 发货：只有已付款的订单能发，条件写在 UPDATE 里，并发的两次发货只有一次生效。
    pub async fn ship(
        &self,
        id: i64,
        carrier: &str,
        tracking: &str,
        actor: &str,
    ) -> Result<(), ResourceError> {
        if !CARRIERS.contains(&carrier) {
            return Err(ResourceError::invalid("请选择快递公司").on_field("carrier"));
        }
        if tracking.trim().len() < 8 {
            return Err(ResourceError::invalid("运单号至少 8 位").on_field("tracking_no"));
        }
        let at = now();
        let txn = self.db().begin().await?;
        let changed = order::Entity::update_many()
            .set(order::ActiveModel {
                status: Set("shipped".to_owned()),
                carrier: Set(Some(carrier.to_owned())),
                tracking_no: Set(Some(tracking.trim().to_owned())),
                shipped_at: Set(Some(at)),
                ..Default::default()
            })
            .filter(order::Column::Id.eq(id))
            .filter(order::Column::Status.eq("paid"))
            .exec(&txn)
            .await?;
        if changed.rows_affected == 0 {
            return Err(ResourceError::conflict(
                "只有已付款的订单可以发货，请刷新后查看订单当前状态",
            ));
        }
        record(
            &txn,
            id,
            "operation",
            "发货",
            &format!("{carrier} {}", tracking.trim()),
            actor,
            at,
        )
        .await?;
        record(
            &txn,
            id,
            "logistics",
            "仓库已发货",
            &format!("{carrier} 已揽收，运单号 {}", tracking.trim()),
            carrier,
            at,
        )
        .await?;
        txn.commit().await?;
        self.orders_changed().await;
        Ok(())
    }

    pub async fn complete(&self, id: i64, actor: &str) -> Result<(), ResourceError> {
        let at = now();
        let txn = self.db().begin().await?;
        let changed = order::Entity::update_many()
            .set(order::ActiveModel {
                status: Set("completed".to_owned()),
                completed_at: Set(Some(at)),
                ..Default::default()
            })
            .filter(order::Column::Id.eq(id))
            .filter(order::Column::Status.eq("shipped"))
            .exec(&txn)
            .await?;
        if changed.rows_affected == 0 {
            return Err(ResourceError::conflict("只有已发货的订单可以确认完成"));
        }
        record(
            &txn,
            id,
            "operation",
            "确认收货",
            "后台代客户确认收货",
            actor,
            at,
        )
        .await?;
        record(
            &txn,
            id,
            "logistics",
            "已签收",
            "收件人已签收",
            "快递员",
            at,
        )
        .await?;
        txn.commit().await?;
        self.orders_changed().await;
        Ok(())
    }

    /// 取消：已付款的订单退回已扣的库存，每个规格写一条入库流水。
    pub async fn cancel(&self, id: i64, reason: &str, actor: &str) -> Result<(), ResourceError> {
        if reason.trim().is_empty() {
            return Err(ResourceError::invalid("请填写取消原因").on_field("reason"));
        }
        let at = now();
        let txn = self.db().begin().await?;
        let Some(model) = order::Entity::find_by_id(id).one(&txn).await? else {
            return Err(ResourceError::not_found("订单不存在"));
        };
        let changed = order::Entity::update_many()
            .set(order::ActiveModel {
                status: Set("cancelled".to_owned()),
                cancelled_at: Set(Some(at)),
                ..Default::default()
            })
            .filter(order::Column::Id.eq(id))
            .filter(order::Column::Status.is_in(["pending", "paid"]))
            .exec(&txn)
            .await?;
        if changed.rows_affected == 0 {
            return Err(ResourceError::conflict("已发货或已结束的订单不能取消"));
        }
        if model.status == "paid" {
            let lines = order_line::Entity::find()
                .filter(order_line::Column::OrderId.eq(id))
                .all(&txn)
                .await?;
            for line in lines {
                let movement = Movement::inbound(
                    line.sku_id,
                    line.quantity,
                    "订单取消退回",
                    &model.number,
                    actor,
                );
                self.apply_move(&txn, &movement, at).await?;
            }
        }
        record(&txn, id, "operation", "取消订单", reason.trim(), actor, at).await?;
        txn.commit().await?;
        self.orders_changed().await;
        Ok(())
    }
}

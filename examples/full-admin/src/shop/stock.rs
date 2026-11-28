//! 库存只经流水变化：每笔入库出库同时改规格的库存并记下结存，流水的结存与规格库存因此一致。

use super::entity::{product, sku, stock_move};
use super::{iso, now, Shop};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::audit::DateTimeUtc;
use kxed::plugins::seaorm::sea_orm::sea_query::Expr;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, ExprTrait,
    QueryFilter, QueryOrder, TransactionTrait,
};
use kxed::serde_json::{json, Value};
use std::collections::BTreeMap;

pub const REASONS_IN: [&str; 3] = ["采购入库", "退货入库", "盘点调增"];
pub const REASONS_OUT: [&str; 3] = ["订单出库", "报损出库", "盘点调减"];

#[derive(Debug, Clone)]
pub struct Movement {
    pub sku_id: i64,
    /// 入库为正、出库为负。
    pub delta: i64,
    pub reason: String,
    pub reference: String,
    pub actor: String,
}

impl Movement {
    pub fn inbound(sku_id: i64, quantity: i64, reason: &str, reference: &str, actor: &str) -> Self {
        Self {
            sku_id,
            delta: quantity,
            reason: reason.to_owned(),
            reference: reference.to_owned(),
            actor: actor.to_owned(),
        }
    }

    pub fn outbound(
        sku_id: i64,
        quantity: i64,
        reason: &str,
        reference: &str,
        actor: &str,
    ) -> Self {
        Self {
            delta: -quantity,
            ..Self::inbound(sku_id, quantity, reason, reference, actor)
        }
    }
}

/// 库存预警的一行：规格低于所属商品的预警线。
#[derive(Debug, Clone)]
pub struct LowStock {
    pub product_id: i64,
    pub product: String,
    pub code: String,
    pub spec: String,
    pub stock: i64,
    pub threshold: i64,
}

impl Shop {
    /// 出库的扣减条件写在 UPDATE 里：库存不够时 0 行受影响，不会扣成负数。
    pub async fn apply_move(
        &self,
        db: &impl ConnectionTrait,
        movement: &Movement,
        at: DateTimeUtc,
    ) -> Result<i64, ResourceError> {
        if movement.delta == 0 {
            return Err(ResourceError::invalid("数量至少为 1").on_field("quantity"));
        }
        let mut update = sku::Entity::update_many()
            .col_expr(
                sku::Column::Stock,
                Expr::col(sku::Column::Stock).add(movement.delta),
            )
            .filter(sku::Column::Id.eq(movement.sku_id));
        if movement.delta < 0 {
            update = update.filter(sku::Column::Stock.gte(-movement.delta));
        }
        if update.exec(db).await?.rows_affected == 0 {
            return Err(
                ResourceError::conflict("库存不足，出库数量不能超过当前库存").on_field("quantity"),
            );
        }
        let balance = sku::Entity::find_by_id(movement.sku_id)
            .one(db)
            .await?
            .map_or(0, |sku| sku.stock);
        stock_move::ActiveModel {
            sku_id: Set(movement.sku_id),
            kind: Set(if movement.delta > 0 { "in" } else { "out" }.to_owned()),
            quantity: Set(movement.delta.abs()),
            balance: Set(balance),
            reason: Set(movement.reason.clone()),
            reference: Set(movement.reference.clone()),
            actor: Set(movement.actor.clone()),
            at: Set(at),
            ..Default::default()
        }
        .insert(db)
        .await?;
        Ok(balance)
    }

    pub async fn record_move(&self, movement: &Movement) -> Result<i64, ResourceError> {
        let txn = self.db().begin().await?;
        let balance = self.apply_move(&txn, movement, now()).await?;
        txn.commit().await?;
        Ok(balance)
    }

    /// 规格选项：`商品名 规格（库存 N）`，给入库出库与代客下单的下拉。
    pub async fn sku_options(&self) -> Result<Vec<(i64, String)>, ResourceError> {
        let products: BTreeMap<i64, String> = product::Entity::find()
            .all(self.db())
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let skus = sku::Entity::find()
            .order_by_asc(sku::Column::ProductId)
            .all(self.db())
            .await?;
        Ok(skus
            .into_iter()
            .map(|sku| {
                let name = products.get(&sku.product_id).cloned().unwrap_or_default();
                (sku.id, format!("{name} {}（库存 {}）", sku.spec, sku.stock))
            })
            .collect())
    }

    pub async fn move_rows(&self) -> Result<Vec<Value>, ResourceError> {
        let products: BTreeMap<i64, String> = product::Entity::find()
            .all(self.db())
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let skus: BTreeMap<i64, sku::Model> = sku::Entity::find()
            .all(self.db())
            .await?
            .into_iter()
            .map(|s| (s.id, s))
            .collect();
        let moves = stock_move::Entity::find()
            .order_by_desc(stock_move::Column::At)
            .order_by_desc(stock_move::Column::Id)
            .all(self.db())
            .await?;
        Ok(moves
            .iter()
            .map(|movement| {
                let sku = skus.get(&movement.sku_id);
                json!({
                    "id": movement.id,
                    "sku_id": movement.sku_id,
                    "sku_code": sku.map(|s| s.code.clone()).unwrap_or_default(),
                    "product": sku.and_then(|s| products.get(&s.product_id).cloned()).unwrap_or_default(),
                    "spec": sku.map(|s| s.spec.clone()).unwrap_or_default(),
                    "kind": movement.kind,
                    "kind_label": if movement.kind == "in" { "入库" } else { "出库" },
                    "quantity": if movement.kind == "in" { movement.quantity } else { -movement.quantity },
                    "balance": movement.balance,
                    "reason": movement.reason,
                    "reference": movement.reference,
                    "actor": movement.actor,
                    "at": iso(&movement.at),
                })
            })
            .collect())
    }

    pub async fn moves_of_product(&self, product_id: i64) -> Result<Vec<Value>, ResourceError> {
        let skus: Vec<i64> = sku::Entity::find()
            .filter(sku::Column::ProductId.eq(product_id))
            .all(self.db())
            .await?
            .into_iter()
            .map(|sku| sku.id)
            .collect();
        let rows = self.move_rows().await?;
        Ok(rows
            .into_iter()
            .filter(|row| row["sku_id"].as_i64().is_some_and(|id| skus.contains(&id)))
            .collect())
    }

    pub async fn low_stock(&self) -> Result<Vec<LowStock>, ResourceError> {
        let products: BTreeMap<i64, product::Model> = product::Entity::find()
            .all(self.db())
            .await?
            .into_iter()
            .map(|p| (p.id, p))
            .collect();
        let skus = sku::Entity::find()
            .order_by_asc(sku::Column::Stock)
            .all(self.db())
            .await?;
        Ok(skus
            .into_iter()
            .filter_map(|sku| {
                let product = products.get(&sku.product_id)?;
                (sku.stock < product.low_stock && product.status != "draft").then(|| LowStock {
                    product_id: product.id,
                    product: product.name.clone(),
                    code: sku.code,
                    spec: sku.spec,
                    stock: sku.stock,
                    threshold: product.low_stock,
                })
            })
            .collect())
    }
}

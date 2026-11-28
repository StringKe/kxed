use super::sku;
use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

/// 库存流水。`balance` 是这一笔之后的结存，与 `shop_skus.stock` 同步写入。
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "shop_stock_moves")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub sku_id: i64,
    /// `in` 入库，`out` 出库。
    pub kind: String,
    pub quantity: i64,
    pub balance: i64,
    pub reason: String,
    /// 关联单号，例如订单号或采购单号。
    pub reference: String,
    pub actor: String,
    pub at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "sku::Entity",
        from = "Column::SkuId",
        to = "sku::Column::Id"
    )]
    Sku,
}

impl ActiveModelBehavior for ActiveModel {}

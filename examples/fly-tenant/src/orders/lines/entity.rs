use crate::orders::entity as order;
use kxed::plugins::livecell::fly::seaorm::account::tables::tenant;
use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};
use kxed::serde::{Deserialize, Serialize};

/// 订单明细：外键 `order_id` 不可空，明细只能随订单新建与删除，不能单独移出或改挂到另一张订单。
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
#[sea_orm(table_name = "fly_order_lines")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
    pub order_id: i64,
    pub item: String,
    pub quantity: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "tenant::Entity",
        from = "Column::TenantId",
        to = "tenant::Column::Id"
    )]
    Tenant,
    #[sea_orm(
        belongs_to = "order::Entity",
        from = "Column::OrderId",
        to = "order::Column::Id"
    )]
    Order,
}

impl ActiveModelBehavior for ActiveModel {}

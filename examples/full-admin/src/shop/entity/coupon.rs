use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "shop_coupons")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub name: String,
    #[sea_orm(unique)]
    pub code: String,
    /// 减免金额，分。
    pub amount: i64,
    /// 满多少可用，分；0 表示无门槛。
    pub min_spend: i64,
    pub starts_on: String,
    pub ends_on: String,
    pub active: bool,
    /// 逗号分隔的可用分类 id，空串表示全部分类。
    pub categories: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "shop_customers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub name: String,
    pub phone: String,
    /// `normal`、`silver`、`gold` 或 `platinum`。
    pub level: String,
    /// 逗号分隔的客户标签。
    pub tags: String,
    /// 省与市，`/` 分隔，例如「浙江/杭州」。
    pub region: String,
    pub note: String,
    pub created_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

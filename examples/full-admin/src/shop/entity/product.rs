use super::category;
use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "shop_products")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub code: String,
    pub name: String,
    pub category_id: i64,
    /// `on_sale`、`off_shelf` 或 `draft`。
    pub status: String,
    pub description: String,
    /// 主图，图片库里的一项，见 `crate::media`。
    pub image: String,
    /// 商品参数，JSON 对象文本，例如 `{"材质":"棉"}`。
    pub attributes: String,
    /// 逗号分隔的商品标签。
    pub tags: String,
    /// 任一规格的库存低于它时进入库存预警。
    pub low_stock: i64,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "category::Entity",
        from = "Column::CategoryId",
        to = "category::Column::Id"
    )]
    Category,
}

impl Related<category::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Category.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}

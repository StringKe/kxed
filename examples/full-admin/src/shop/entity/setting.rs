use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

/// 店铺设置只有 id 为 1 的一行。
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "shop_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i64,
    pub shop_name: String,
    pub service_phone: String,
    /// 店铺公告，富文本文档的 JSON 文本；空串表示没有公告。
    pub notice: String,
    pub open_time: String,
    pub close_time: String,
    pub auto_cancel_minutes: i64,
    /// 满多少包邮，分。
    pub free_shipping_from: i64,
    pub shipping_fee: i64,
    /// 逗号分隔的快递公司。
    pub carriers: String,
    pub invoice_enabled: bool,
    /// 新商品缺省的库存预警线。
    pub low_stock_default: i64,
    pub updated_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

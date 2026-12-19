//! 后台「订单管理」角标的数据：待发货订单数，以及订单写入成功后发给在线后台页面的变化信号。

use super::order;
use crate::shop::Shop;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
use kxed::serde_json::json;

/// 订单变化的 Livecell topic。页面只把它当作「有变化」的信号，计数按各自管理员重新查询。
pub const TOPIC: &str = "shop.orders";

impl Shop {
    /// 已付款、等待发货的订单数。
    pub async fn awaiting_shipment(&self) -> Result<u64, ResourceError> {
        Ok(order::Entity::find()
            .filter(order::Column::Status.eq("paid"))
            .count(self.db())
            .await?)
    }

    /// 订单写入成功后调用：通知全部在线后台页面重算角标。推送失败不影响已经提交的订单，只记日志。
    pub(crate) async fn orders_changed(&self) {
        let Some(live) = self.live() else {
            return;
        };
        if let Err(error) = live.publish(TOPIC, "changed", json!({})).await {
            kxed::tracing::warn!(%error, "order change signal was not published");
        }
    }
}

//! 店铺设置：只有一行，保存后代客下单的运费、待办与新商品预警线立即按新值计算。

use super::entity::setting;
use super::{now, Shop};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
use kxed::serde_json::json;

pub const SETTINGS_ID: i64 = 1;

pub fn defaults() -> setting::Model {
    setting::Model {
        id: SETTINGS_ID,
        shop_name: super::TENANT_NAME.to_owned(),
        service_phone: "400-820-1234".to_owned(),
        notice: json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "双十二预售", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "已开启，12 月 10 日前付款的订单 48 小时内发货。"},
        ]}]})
        .to_string(),
        open_time: "09:00".to_owned(),
        close_time: "22:00".to_owned(),
        auto_cancel_minutes: 30,
        free_shipping_from: 9900,
        shipping_fee: 800,
        carriers: "顺丰速运,中通快递".to_owned(),
        invoice_enabled: true,
        low_stock_default: 20,
        updated_at: now(),
    }
}

impl Shop {
    pub async fn settings(&self) -> Result<setting::Model, ResourceError> {
        let model = setting::Entity::find_by_id(SETTINGS_ID)
            .one(self.db())
            .await?
            .unwrap_or_else(defaults);
        self.remember_low_stock_default(model.low_stock_default);
        Ok(model)
    }

    pub async fn save_settings(
        &self,
        mut settings: setting::Model,
    ) -> Result<setting::Model, ResourceError> {
        if settings.open_time >= settings.close_time {
            return Err(ResourceError::invalid("打烊时间要晚于开店时间").on_field("close_time"));
        }
        if !(5..=1440).contains(&settings.auto_cancel_minutes) {
            return Err(ResourceError::invalid("自动取消时间为 5 到 1440 分钟")
                .on_field("auto_cancel_minutes"));
        }
        if settings.shipping_fee < 0 || settings.free_shipping_from < 0 {
            return Err(ResourceError::invalid("运费与包邮门槛不能为负").on_field("shipping_fee"));
        }
        settings.id = SETTINGS_ID;
        settings.updated_at = now();
        let active: setting::ActiveModel = settings.clone().into();
        let exists = setting::Entity::find_by_id(SETTINGS_ID)
            .one(self.db())
            .await?
            .is_some();
        let saved = if exists {
            active.reset_all().update(self.db()).await?
        } else {
            setting::ActiveModel {
                id: Set(SETTINGS_ID),
                ..active
            }
            .insert(self.db())
            .await?
        };
        self.remember_low_stock_default(saved.low_stock_default);
        Ok(saved)
    }
}

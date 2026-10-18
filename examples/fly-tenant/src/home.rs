//! Panel 首页 `/t/{tenant}`：本租户订单的仪表盘，数字来自订单表的聚合查询，按租户隔离。
//! 订单列表结果页的「返回上一级」也落在这里。

use crate::i18n::MESSAGES;
use crate::orders::{Orders, Summary, CURRENCY};
use kxed::plugins::livecell::fly::{
    DashboardContract, DashboardWidget, DashboardWidgets, ResourceError, WidgetData,
};
use kxed::plugins::livecell::sdui::widgets::iso_utc;
use kxed::plugins::livecell::sdui::{PageLanguage, Stat, StatWidget, Viewer};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Home {
    orders: Orders,
}

impl Home {
    pub fn new(orders: Orders) -> Self {
        Self { orders }
    }
}

impl DashboardContract for Home {
    fn label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "order-home")
    }

    fn description(page: &impl PageLanguage) -> Option<String> {
        Some(MESSAGES.text(page, "order-home-description"))
    }

    fn refresh_label(page: &impl PageLanguage) -> Option<String> {
        Some(MESSAGES.text(page, "order-home-refresh"))
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new().widget(TenantOrders(self.orders.clone()))
    }
}

/// 本租户订单数、金额合计与本人创建的订单数。订单数是 0 时如实显示 0：这是查询得到的读数，不是没有数据。
struct TenantOrders(Orders);

/// 卡片的读数与订单数指向的列表地址，都在 `load` 里按可信 viewer 算好。
struct Reading {
    summary: Summary,
    list: String,
}

impl DashboardWidget for TenantOrders {
    type Data = Reading;
    type Widget = StatWidget;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Reading>, ResourceError> {
        let summary = self.0.summary(viewer).await?;
        let list = format!("/t/{}/orders", viewer.tenant().unwrap_or_default());
        Ok(WidgetData::new(Reading { summary, list }).with_updated_at(now()))
    }

    fn build(&self, reading: Option<&Reading>) -> StatWidget {
        let card = StatWidget::make().heading(MESSAGES.label("order-summary"));
        let Some(Reading { summary, list }) = reading else {
            return card;
        };
        card.stat(Stat::number(MESSAGES.label("order-count"), summary.orders as f64).url(list))
            .stat(
                Stat::number(MESSAGES.label("order-amount-total"), summary.amount as f64)
                    .currency(CURRENCY),
            )
            .stat(Stat::number(
                MESSAGES.label("order-mine"),
                summary.mine as f64,
            ))
    }
}

/// 示例不带时区配置，取数时间按 UTC 写到分钟。
fn now() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let iso = iso_utc(millis);
    format!("{} UTC", iso[..16].replace('T', " "))
}

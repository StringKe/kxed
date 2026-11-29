//! 订单详情页：一个 Infolist 把一条记录写成只读 `<dl>`，一组 Widget 把同一条记录的汇总画成统计卡与 Apache ECharts 交互图表。页面不取数、不轮询，刷新由用户动作触发。

mod dashboard;
use kxed::plugins::livecell::elements::{HtmlA, HtmlButton, HtmlDiv, HtmlH1, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ColorEntry, ComponentEvent, EventCtx, Html, IconEntry, Infolist, ListEntry, LiveComponent,
    LiveError, LiveResult, NumberEntry, RenderCtx, RepeatableEntry, SchemaRender, TextEntry,
};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

/// 自定义色画在图形上而不是文字上：单一色值无法在亮暗两套底色上都达到文字 4.5 的对比度。
const SHIPPED_ICON: &str = concat!(
    "<svg viewBox=\"0 0 16 16\" width=\"16\" height=\"16\" aria-hidden=\"true\">",
    "<path d=\"M3 8.5l3 3 7-7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\"/></svg>",
    "<span class=\"kxed-sr-only\">shipped</span>"
);

/// 订单金额按美元存储，详情条目与仪表盘统计卡都写成带千分位与两位小数的 `$1,200.00`。
const CURRENCY: &str = "$";

/// 进程内共享的订单快照。页面工厂是同步的，只克隆这个句柄，取数留给 mount。
#[derive(Clone)]
pub struct Orders(Arc<Value>);

impl Orders {
    pub fn seed() -> Self {
        Self(Arc::new(json!({
            "id": "ORD-4821",
            "status": "shipped",
            "placed_at": "2026-08-31",
            "note": null,
            "brand_color": "#2563eb",
            "customer": {
                "name": "Ada Lovelace",
                "email": "ada@example.com",
                "team": {"name": "Analytics"}
            },
            "tags": ["priority", "reorder", "gift", "fragile"],
            "lines": [
                {"sku": "KX-1", "title": "Framework licence", "qty": 2, "amount": 240},
                {"sku": "KX-2", "title": "Support hours", "qty": 8, "amount": 960},
                {"sku": "KX-3", "title": "Onboarding", "qty": 1, "amount": 180}
            ],
            "daily_revenue": [
                {"day": "Aug 25", "amount": 820},
                {"day": "Aug 26", "amount": 940},
                {"day": "Aug 27", "amount": 610},
                {"day": "Aug 28", "amount": 1180},
                {"day": "Aug 29", "amount": 1330},
                {"day": "Aug 30", "amount": 1010},
                {"day": "Aug 31", "amount": 1380}
            ],
            "daily_target": 1000
        })))
    }

    pub fn page(&self) -> DetailPage {
        DetailPage {
            orders: self.clone(),
            record: self.0.clone(),
        }
    }
}

pub struct DetailPage {
    orders: Orders,
    record: Arc<Value>,
}

impl DetailPage {
    /// 记录直接交给 Infolist，取值路径相对记录本身：`customer.team.name` 一路下钻，`lines` 这类对象数组交给 `RepeatableEntry` 展开成嵌套 `<dl>`。
    fn infolist(&self) -> Infolist {
        Infolist::make(self.record.as_ref().clone())
            .entry(
                TextEntry::make("id")
                    .label("Order")
                    .copyable()
                    .tooltip("Immutable order reference")
                    .column_span(2u16)
                    .column_span_md(1u16),
            )
            .entry(
                IconEntry::make("status")
                    .icon("shipped", Html::dangerously_from_raw(SHIPPED_ICON))
                    .color("shipped", "#16a34a")
                    .fallback(Html::text("pending"))
                    .inline(),
            )
            .entry(TextEntry::make("customer.name").label("Customer"))
            .entry(
                TextEntry::make("customer.email")
                    .label("Email")
                    .copyable()
                    .tooltip("Receipts are sent here"),
            )
            .entry(TextEntry::make("customer.team.name").label("Team"))
            .entry(ColorEntry::make("brand_color").label("Brand"))
            .entry(TextEntry::make("placed_at").label("Placed at").inline())
            .entry(
                TextEntry::make("note")
                    .label("Note")
                    .placeholder("no note")
                    .default(json!("nothing recorded"))
                    .column_span(2u16),
            )
            .entry(ListEntry::make("tags").label("Tags").limit(3))
            .entry(
                RepeatableEntry::make("lines")
                    .label("Lines")
                    .entry(TextEntry::make("sku").inline())
                    .entry(TextEntry::make("title").label("Item"))
                    .entry(TextEntry::make("qty").label("Quantity").inline())
                    .entry(
                        NumberEntry::make("amount")
                            .label("Amount")
                            .inline()
                            .currency(CURRENCY),
                    ),
            )
    }
}

impl LiveComponent for DetailPage {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "refresh" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        // widget 不轮询：重新读取订单快照由这次用户动作触发，morph 只替换有变化的部分。
        self.record = self.orders.0.clone();
        ctx.notify("success", "Dashboard refreshed");
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let footer = HtmlDiv::new()
            .class("foundation-row")
            .child(
                HtmlButton::new()
                    .class("kxed-button kxed-color-default")
                    .data("kxed-size", "sm")
                    .r#type("button")
                    .data("livecell-click", "refresh")
                    .child(Html::text("Refresh dashboard")),
            )
            .child(
                HtmlA::new()
                    .href("/users")
                    .data("livecell-navigate", "")
                    .child(Html::text("Users")),
            )
            .to_html();
        HtmlSection::new()
            .child(super::chrome::nav_bar("/detail"))
            .child(HtmlH1::new().child(Html::text("Order detail")))
            .child(ctx.render(self.infolist()))
            .child(ctx.render(dashboard::widgets(&self.record)))
            .child(footer)
            .to_html()
    }
}

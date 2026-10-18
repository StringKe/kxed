//! 订单详情页：一个 Infolist 把一条记录写成只读 `<dl>`，一组 Widget 把同一条记录的
//! 汇总画成统计卡与服务端渲染的 SVG 图表。页面不取数、不轮询，刷新由用户动作触发。

mod dashboard;
use kxed::plugins::livecell::elements::{HtmlA, HtmlButton, HtmlH1, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ClosureCtx, ColorEntry, ComponentEvent, EventCtx, Html, IconEntry, Infolist, ListEntry,
    LiveComponent, LiveError, LiveResult, RenderCtx, RepeatableEntry, SchemaRender, TextEntry,
};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

/// 自定义色画在图形上而不是文字上：单一色值无法在亮暗两套底色上都达到文字 4.5 的对比度。
const SHIPPED_ICON: &str = concat!(
    "<svg viewBox=\"0 0 16 16\" width=\"16\" height=\"16\" aria-hidden=\"true\">",
    "<path d=\"M3 8.5l3 3 7-7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\"/></svg>",
    "<span class=\"kxed-sr-only\">shipped</span>"
);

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
                {"sku": "KX-1", "title": "Framework licence", "qty": 2, "amount": 24000},
                {"sku": "KX-2", "title": "Support hours", "qty": 8, "amount": 96000},
                {"sku": "KX-3", "title": "Onboarding", "qty": 1, "amount": 18000}
            ],
            "daily_revenue": [
                {"day": "Aug 25", "amount": 82000},
                {"day": "Aug 26", "amount": 94000},
                {"day": "Aug 27", "amount": 61000},
                {"day": "Aug 28", "amount": 118000},
                {"day": "Aug 29", "amount": 133000},
                {"day": "Aug 30", "amount": 101000},
                {"day": "Aug 31", "amount": 138000}
            ],
            "daily_target": 100000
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
    /// 记录直接交给 Infolist，取值路径相对记录本身：`customer.team.name` 一路下钻，
    /// `lines` 这类对象数组交给 `RepeatableEntry` 展开成嵌套 `<dl>`。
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
                        TextEntry::make("amount")
                            .label("Amount")
                            .inline()
                            .format_state_using(money),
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
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Order detail")))
            .child(ctx.render(self.infolist()))
            .child(ctx.render(dashboard::widgets(&self.record)))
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
            .to_html()
    }
}

/// 金额以最小货币单位存储，本地化格式化属于产品决定，schema 层不带区域设置。
fn money(ctx: &ClosureCtx) -> String {
    let cents = ctx.get("amount").and_then(Value::as_i64).unwrap_or(0);
    format!("$ {}.{:02}", cents / 100, cents % 100)
}

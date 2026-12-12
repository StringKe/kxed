//! 结果页：代客下单成功后落在「下单成功」，库存不足这类失败落在「操作失败」。
//! 两页都不在导航里，地址带上订单 id 或失败原因代码，刷新与分享后仍显示同一结果。

use super::page::{query_param, PageCtx};
use super::place;
use kxed::plugins::livecell::sdui::{
    Infolist, Link, NumberEntry, ResourcePage, ResultView, RouteSkeleton, Schema, SchemaRender,
    TextEntry,
};
use kxed::plugins::livecell::{Lazy, LiveComponent, LiveResult, MountCtx, RenderCtx, RenderSink};
use kxed::serde_json::Value;

pub const PLACED: &str = "/results/order-placed";
pub const FAILED: &str = "/results/order-failed";

/// 失败原因代码与给运营看的说明。
pub const REASONS: [(&str, &str); 3] = [
    (
        "stock",
        "所选规格库存不足，订单没有写入，库存未变化。请补货或减少数量后重新下单。",
    ),
    ("customer", "所选客户已不存在，订单没有写入。"),
    (
        "unknown",
        "订单没有写入，请稍后重试；问题持续时请联系技术支持。",
    ),
];

pub struct Placed {
    ctx: PageCtx,
    order: Option<Value>,
}

impl Placed {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx, order: None }
    }
}

impl LiveComponent for Placed {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let id = query_param(ctx.query(), "order").and_then(|id| id.parse::<i64>().ok());
        if let Some(id) = id {
            self.order = self.ctx.shop.order(id).await.ok().flatten();
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("下单成功".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let again = Link::make("继续下单", self.ctx.url(place::PATH))
            .button()
            .outlined();
        let Some(order) = &self.order else {
            let view = ResultView::not_found()
                .title("没有找到这笔订单")
                .extra(Schema::new().component(again));
            ResourcePage::make("下单结果").render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&view, sink)),
                sink,
            );
            return;
        };
        let id = order["id"].as_i64().unwrap_or_default();
        let detail = Link::make("查看订单", self.ctx.url(&super::orders::detail_path(id)))
            .skeleton(RouteSkeleton::Detail)
            .button();
        let summary = Infolist::make(order.clone())
            .columns(2u8)
            .entry(TextEntry::make("number").label("订单号").copyable())
            .entry(TextEntry::make("customer").label("客户"))
            .entry(
                NumberEntry::make("total")
                    .label("实付金额")
                    .currency(crate::shop::CURRENCY),
            )
            .entry(NumberEntry::make("items").label("商品件数"));
        let view = ResultView::success()
            .title("下单成功")
            .subtitle(format!(
                "订单 {} 已确认收款，库存已扣减，可以安排发货。",
                order["number"].as_str().unwrap_or_default()
            ))
            .content(Schema::new().component(summary))
            .extra(Schema::new().component(detail).component(again));
        ResourcePage::make("下单结果").render(
            &ctx,
            Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&view, sink)),
            sink,
        );
    }
}

pub struct Failed {
    ctx: PageCtx,
    reason: &'static str,
}

impl Failed {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            reason: REASONS[2].1,
        }
    }
}

impl LiveComponent for Failed {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let code = query_param(ctx.query(), "reason").unwrap_or("unknown");
        self.reason = REASONS
            .iter()
            .find(|(key, _)| *key == code)
            .map_or(REASONS[2].1, |(_, text)| text);
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("操作失败".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let back = Link::make("返回修改", self.ctx.url(place::PATH)).button();
        let orders = Link::make("查看订单列表", self.ctx.url("/orders"))
            .skeleton(RouteSkeleton::List)
            .button()
            .outlined();
        let view = ResultView::error()
            .title("下单失败")
            .subtitle(self.reason)
            .extra(Schema::new().component(back).component(orders));
        ResourcePage::make("下单结果").render(
            &ctx,
            Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&view, sink)),
            sink,
        );
    }
}

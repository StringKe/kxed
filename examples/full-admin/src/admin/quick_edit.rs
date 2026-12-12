//! 上下架与预警：运营按表格逐行切换上下架、改库存预警线，改完即写库，不进编辑页。
//! 每次编辑都由 `Table::edit` 复核列与行都在当前页，再经 service 写入。

use super::page::{field, memory_list, PageCtx};
use crate::shop::catalog::STATUSES;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::sdui::{
    ClosureCtx, ColumnOption, FilterOption, FiltersLayout, ImageColumn, Notification, NumberColumn,
    ResourcePage, SchemaRender, SelectColumn, SelectFilter, Table, TableEvent, TableState,
    TextColumn, TextInputColumn, ToggleColumn,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, Lazy, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
    RenderSink,
};
use kxed::serde_json::Value;

pub const PATH: &str = "/quick-edit";
const TABLE: &str = "quick";

pub struct QuickEdit {
    ctx: PageCtx,
    table: TableState,
}

impl QuickEdit {
    pub fn new(ctx: PageCtx) -> Self {
        let shop = ctx.shop.clone();
        let source = kxed::plugins::livecell::sdui::record_loader(move |query| {
            let shop = shop.clone();
            async move { Ok(memory_list(shop.product_rows().await?, &query, &["name", "code"]).await?) }
        });
        Self {
            ctx,
            table: TableState::new(TABLE, source),
        }
    }

    fn table(&self) -> Table {
        let statuses = STATUSES
            .iter()
            .map(|(value, label)| FilterOption::new(*value, *label));
        let options = STATUSES
            .iter()
            .map(|(value, label)| ColumnOption::new(*value, *label));
        Table::make(&self.table)
            .searchable()
            .search_placeholder("商品名称或编码")
            .filters_layout(FiltersLayout::Light)
            .filter(SelectFilter::make("status").label("状态").options(statuses))
            .column(
                ImageColumn::make("image")
                    .label("主图")
                    .dimensions(32, 32)
                    .width("4rem"),
            )
            .column(
                TextColumn::make("name")
                    .label("商品")
                    .grow()
                    .description_below(field("code")),
            )
            .column(ToggleColumn::make("on_sale").label("在售").width("6rem"))
            .column(
                SelectColumn::make("status")
                    .label("状态")
                    .options(options)
                    .width("9rem"),
            )
            .column(
                TextInputColumn::make("low_stock")
                    .label("预警线")
                    .numeric()
                    .width("7rem"),
            )
            .column(
                NumberColumn::make("stock")
                    .label("库存")
                    .width("6rem")
                    .align_end(),
            )
            .stacked_on_narrow()
    }

    async fn apply(
        &self,
        column: &str,
        id: i64,
        value: &Value,
    ) -> Result<&'static str, ResourceError> {
        let shop = &self.ctx.shop;
        match column {
            "on_sale" => {
                let status = if value.as_bool().unwrap_or(value == "true") {
                    "on_sale"
                } else {
                    "off_shelf"
                };
                shop.set_status(&[id], status).await.map(|_| {
                    if status == "on_sale" {
                        "已上架"
                    } else {
                        "已下架"
                    }
                })
            }
            "status" => shop
                .set_status(&[id], value.as_str().unwrap_or_default())
                .await
                .map(|_| "状态已更新"),
            "low_stock" => {
                let threshold = value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
                    .unwrap_or(-1);
                shop.set_low_stock(id, threshold)
                    .await
                    .map(|()| "预警线已更新")
            }
            _ => Err(crate::shop::failed("这一列不能编辑")),
        }
    }
}

impl LiveComponent for QuickEdit {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        if let Some(edit) = self.table().edit(&ClosureCtx::empty(), &event) {
            let id = edit
                .key
                .parse::<i64>()
                .map_err(|_| LiveError::not_found("商品不存在"))?;
            // 连续改几行时通知要说清改的是哪一件商品。
            let name = self
                .table
                .records()
                .iter()
                .find(|record| record.key() == edit.key)
                .and_then(|record| record.value()["name"].as_str().map(str::to_owned))
                .unwrap_or_default();
            match self.apply(&edit.column, id, &edit.value).await {
                Ok(notice) => Notification::success(format!("{name} {notice}")).send(ctx),
                Err(error) => Notification::danger(format!("{name} {}", error.message())).send(ctx),
            }
            self.table.load().await;
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Reload => {
                self.table.sync_url(ctx);
                Ok(())
            }
            TableEvent::Unchanged => Ok(()),
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn title(&self) -> Option<String> {
        Some("上下架与预警".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ResourcePage::make("上下架与预警")
            .subheading("逐行切换上下架、修改库存预警线，改完立即生效")
            .render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| ctx.render(self.table(), sink)),
                sink,
            );
    }
}

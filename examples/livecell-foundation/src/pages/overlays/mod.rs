//! 容器里的浮层：覆盖卡片底部动作菜单、卡片外观 Infolist 首行 Tooltip、区域滚动表格行内菜单、Drawer 内表格工具条与底部建议浮层，以及无标题删除确认与表单对话框。
//! 浏览器回归逐个展开，核对浮层伸出容器后不被裁切，且 lg Drawer 内工具条控件与页面工具条同高。

mod shipments;
mod warehouses;

use kxed::plugins::livecell::sdui::{
    ActionOutcome, ActionSet, ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult,
    MountCtx, RenderCtx, RenderSsr, SchemaRender, TableEvent, TableQuery, TableState,
};
use kxed::prelude::*;
use kxed::view::view;

use shipments::{
    dispatch_actions, dispatch_card, rates, rates_table, shipment_drawer, shipment_facts,
    shipments, shipments_table, summary_card,
};
use warehouses::{warehouse_actions, warehouses, warehouses_table};

pub struct OverlaysPage {
    table: TableState,
    rates: TableState,
    warehouses: TableState,
    dispatch: ActionSet,
    warehouse_actions: ActionSet,
}

#[derive(Debug, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Csv,
    Xlsx,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct ExportShipments {
    #[serde(default)]
    #[garde(skip)]
    pub format: ExportFormat,
}

/// 把运单导出排进队列。
#[mutation(name = "shipments.export", public)]
pub(crate) async fn export_shipments(_ctx: &AppCtx, _input: ExportShipments) -> Result<(), AppErr> {
    Ok(())
}

/// 删除待发运的运单 SHP-2041。
#[mutation(name = "shipments.delete", public)]
pub(crate) async fn delete_shipment(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

/// 删除一个仓库节点。
#[mutation(name = "warehouses.delete", public)]
pub(crate) async fn delete_warehouse(_ctx: &AppCtx, _input: Id<u64>) -> Result<(), AppErr> {
    Ok(())
}

impl Default for OverlaysPage {
    fn default() -> Self {
        let warehouses = TableState::new("warehouses", warehouses())
            .with_defaults(TableQuery::new().with_tree("parent_id"));
        let warehouse_capabilities =
            warehouses_table(&warehouses, &warehouse_actions()).capabilities();
        let table = TableState::new("shipments", shipments())
            .with_defaults(TableQuery::new().with_per_page(10));
        let capabilities = shipments_table(&table).capabilities();
        let rates =
            TableState::new("rates", rates()).with_defaults(TableQuery::new().with_per_page(5));
        let rate_capabilities = rates_table(&rates).capabilities();
        Self {
            table: table.declare(capabilities),
            rates: rates.declare(rate_capabilities),
            warehouses: warehouses.declare(warehouse_capabilities),
            dispatch: dispatch_actions(),
            warehouse_actions: warehouse_actions(),
        }
    }
}

impl LiveComponent for OverlaysPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        self.rates.load().await;
        self.warehouses.load().await;
        let procedures = ctx.procedures()?;
        self.warehouse_actions
            .collect(&self.warehouses, procedures)
            .await?;
        self.dispatch.collect(&self.table, procedures).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let dispatched = self.dispatch.handle(&event, ctx, &self.table).await?;
        if dispatched != ActionOutcome::Ignored
            || self
                .warehouse_actions
                .handle(&event, ctx, &self.warehouses)
                .await?
                != ActionOutcome::Ignored
        {
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Reload => {
                self.table.sync_url(ctx);
                return Ok(());
            }
            TableEvent::Unchanged => return Ok(()),
            TableEvent::Ignored => {}
        }
        // Drawer 里的表格只在面板内筛选，树形表格只展开节点，查询都不写回地址。
        if !matches!(self.rates.handle(&event, ctx).await, TableEvent::Ignored) {
            return Ok(());
        }
        match self.warehouses.handle(&event, ctx).await {
            TableEvent::Reload | TableEvent::Unchanged => {
                self.warehouse_actions
                    .collect(&self.warehouses, ctx.procedures()?)
                    .await
            }
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <section>
                <h1>"Overlays"</h1>
                {(
                    ctx.render(summary_card()),
                    ctx.render(dispatch_card(&self.dispatch)),
                    ctx.render(shipment_facts()),
                    ctx.render(shipments_table(&self.table)),
                    ctx.render(warehouses_table(&self.warehouses, &self.warehouse_actions)),
                    ctx.render(shipment_drawer(&self.rates)),
                )}
            </section>
        }
    }
}

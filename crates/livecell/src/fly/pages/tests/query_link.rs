//! 自定义页面的 `query_link` 页头动作：从 `query_link_table` 给出的表格取查询串。

use super::admin_panel;
use crate::fly::pages::{PageBody, PageContract, PageState};
use crate::fly::parts::{FlyTable, PageActions};
use crate::fly::{ResourceAction, ResourceError};
use crate::sdui::table::{MemoryRecords, TableState};
use crate::sdui::{
    ComponentEvent, EventCtx, LivecellRuntime, MountCtx, PageLanguage, Table, TextColumn, Viewer,
};
use serde_json::json;

struct Rates(FlyTable, PageActions);

impl Rates {
    fn new() -> Self {
        let rows = MemoryRecords::new([json!({"id": "1", "pair": "USD/INR"})]);
        let table = FlyTable::new("rates", rows, |state| {
            Table::make(state)
                .searchable()
                .column(TextColumn::make("pair").searchable())
        });
        let toolbar = ResourceAction::page("report")
            .configure(|a| a.label("Report"))
            .query_link("/downloads/report")
            .in_toolbar();
        Self(table, PageActions::new(vec![toolbar]))
    }
}

impl PageContract for Rates {
    fn route() -> &'static str {
        "rates"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "Rates".to_owned()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("export")
                .configure(|a| a.label("Export").extra_attribute("download", ""))
                .query_link("/downloads/rates"),
        ]
    }

    fn query_link_table(&self) -> Option<&TableState> {
        Some(self.0.state())
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.1.allow_all(ctx.viewer());
        self.0.mount(ctx).await
    }

    async fn event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        self.0.handle_event(&event, ctx).await;
        Ok(())
    }

    fn schema_state(&self, state: &mut PageState) {
        state.table(&self.0);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.toolbar(&self.1).table(&self.0);
    }
}

#[tokio::test]
async fn a_custom_page_header_link_follows_its_table() {
    let runtime = LivecellRuntime::default();
    admin_panel()
        .fly_page(Rates::new)
        .register(&runtime)
        .unwrap();
    let mut page = runtime
        .test("/admin/rates", Viewer::authenticated("op"))
        .await
        .unwrap();
    page.assert_see("href=\"/downloads/rates\"");
    page.assert_see(" download=\"\"");
    page.assert_see("href=\"/downloads/report\"");

    page.set("field:$table.rates.search", "USD")
        .sync()
        .await
        .unwrap();
    page.assert_see("href=\"/downloads/rates?rates_search=USD\"");
    page.assert_see("href=\"/downloads/report?rates_search=USD\"");
}

//! ListPage 运营 UX 闭环测试：`FilterTabs` 接入、`PaginationMode::Simple`、审批清空末页自动回翻与空态区分。

use super::ListPage;
use crate::fly::resource::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceRoutes,
};
use crate::sdui::schema::Schema;
use crate::sdui::table::{
    FilterOption, FilterTabs, MemoryRecords, PaginationMode, RecordPage, RecordSource,
    SelectFilter, Table, TableQuery, TableState, TableTab,
};
use crate::sdui::{Effect, LivecellRuntime, ServerMessage, TextColumn, Viewer};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const ACTION_APPROVE: &str = "approve";

#[derive(Clone)]
struct ReviewQueue<const SIMPLE: bool> {
    rows: Arc<Mutex<Vec<Value>>>,
}

impl<const SIMPLE: bool> ReviewQueue<SIMPLE> {
    fn seeded() -> Self {
        Self {
            rows: Arc::new(Mutex::new(vec![
                json!({"id": 1, "title": "Order 1", "region": "us", "status": "pending"}),
                json!({"id": 2, "title": "Order 2", "region": "us", "status": "pending"}),
                json!({"id": 3, "title": "Order 3", "region": "eu", "status": "pending"}),
                json!({"id": 4, "title": "Order 4", "region": "us", "status": "approved"}),
            ])),
        }
    }

    fn count_status(&self, status: &str) -> u64 {
        self.rows
            .lock()
            .expect("rows lock")
            .iter()
            .filter(|row| row.get("status").and_then(Value::as_str) == Some(status))
            .count() as u64
    }
}

impl<const SIMPLE: bool> ResourceContract for ReviewQueue<SIMPLE> {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Review".to_owned()
    }

    fn pagination_mode() -> PaginationMode {
        if SIMPLE {
            PaginationMode::Simple
        } else {
            PaginationMode::Standard
        }
    }

    fn filter_tabs(&self, _viewer: &Viewer) -> FilterTabs {
        let total = self.rows.lock().expect("rows lock").len() as u64;
        FilterTabs::make([
            TableTab::make("all", "All").badge_count(total),
            TableTab::make("pending", "Pending")
                .badge_count(self.count_status("pending"))
                .filter("status", json!("pending"))
                .columns(["title", "status"]),
            TableTab::make("approved", "Approved")
                .badge_count(self.count_status("approved"))
                .filter("status", json!("approved")),
            TableTab::make("rejected", "Rejected")
                .badge_count(self.count_status("rejected"))
                .filter("status", json!("rejected")),
        ])
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").label("Title"))
            .column(TextColumn::make("region").label("Region"))
            .column(TextColumn::make("status").label("Status"))
            .filter(
                SelectFilter::make("region")
                    .label("Region")
                    .options([FilterOption::plain("us"), FilterOption::plain("eu")]),
            )
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_per_page(2)
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn actions() -> Vec<ResourceAction> {
        vec![ResourceAction::new(ACTION_APPROVE, ActionScope::Record)]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(action == ACTION_APPROVE)
    }

    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<(), ResourceError> {
        if action == ACTION_APPROVE {
            if let ActionTarget::Record(id) = target {
                let mut rows = self.rows.lock().expect("rows lock");
                if let Some(row) = rows.iter_mut().find(|r| r["id"] == json!(id)) {
                    row["status"] = json!("approved");
                }
            }
        }
        Ok(())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = self.rows.lock().expect("rows lock").clone();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("not found"))
    }
}

fn runtime_for<const SIMPLE: bool>(queue: &ReviewQueue<SIMPLE>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let cloned = queue.clone();
    runtime
        .page("/reviews", move || {
            ListPage::with_routes(cloned.clone(), ResourceRoutes::new("/reviews"))
        })
        .expect("register review list route");
    runtime
}

fn navigated(reply: &ServerMessage) -> Vec<&str> {
    reply
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Navigate { url } => Some(url.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn list_page_approving_last_row_on_last_page_auto_flips_in_simple_and_standard_modes() {
    for simple in [false, true] {
        if simple {
            let queue = ReviewQueue::<true>::seeded();
            let runtime = runtime_for(&queue);
            let mut page = runtime
                .test("/reviews?tab=pending&reviews_page=2", Viewer::anonymous())
                .await
                .expect("mount simple page 2");
            page.assert_see("Order 3")
                .assert_dont_see("Order 1")
                .assert_see("data-pagination-mode=\"simple\"");
            let reply = page
                .call("$resource.action.approve", [json!("3")])
                .await
                .expect("approve last row");
            assert_eq!(reply.error, None);
            assert!(
                navigated(reply)
                    .iter()
                    .any(|url| !url.contains("reviews_page=2")),
                "应自动回翻上一页：{:?}",
                navigated(reply)
            );
            assert_eq!(queue.count_status("pending"), 2);
        } else {
            let queue = ReviewQueue::<false>::seeded();
            let runtime = runtime_for(&queue);
            let mut page = runtime
                .test("/reviews?tab=pending&reviews_page=2", Viewer::anonymous())
                .await
                .expect("mount standard page 2");
            page.assert_see("Order 3").assert_dont_see("Order 1");
            let reply = page
                .call("$resource.action.approve", [json!("3")])
                .await
                .expect("approve last row");
            assert_eq!(reply.error, None);
            assert!(
                navigated(reply)
                    .iter()
                    .any(|url| !url.contains("reviews_page=2")),
                "应自动回翻上一页：{:?}",
                navigated(reply)
            );
        }
    }
}

#[tokio::test]
async fn list_page_keeps_tabs_on_empty_non_default_tab_and_distinguishes_filtered_empty() {
    let queue = ReviewQueue::<false>::seeded();
    let runtime = runtime_for(&queue);

    // 非默认标签 rejected 为空时，保留表格与标签栏供切换，不显示 0 筛选徽标。
    let empty_tab = runtime
        .mount("/reviews", Some("tab=rejected"), Viewer::anonymous())
        .await
        .expect("mount empty tab")
        .html
        .__rendered()
        .to_string();
    assert!(
        empty_tab.contains("class=\"kxed-table-tabs\""),
        "{empty_tab}"
    );
    assert!(empty_tab.contains("<table"), "{empty_tab}");
    assert!(
        !empty_tab.contains("kxed-table-filter-count"),
        "无激活筛选时不显示 0 徽标：{empty_tab}"
    );
    assert!(
        !empty_tab.contains("Clear filters"),
        "非筛选导致的空标签不显示清除筛选按钮：{empty_tab}"
    );

    // 激活筛选后无匹配结果：明确提示无匹配并附一键清除筛选按钮。
    let filtered_empty = runtime
        .mount(
            "/reviews",
            Some("tab=approved&reviews_f_region=eu"),
            Viewer::anonymous(),
        )
        .await
        .expect("mount filtered empty")
        .html
        .__rendered()
        .to_string();
    assert!(
        filtered_empty.contains("No matching records"),
        "{filtered_empty}"
    );
    assert!(filtered_empty.contains("Clear filters"), "{filtered_empty}");
    assert!(
        filtered_empty.contains("<span class=\"kxed-table-filter-count\">1</span>"),
        "{filtered_empty}"
    );
}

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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const ACTION_APPROVE: &str = "approve";

#[derive(Clone)]
struct ReviewQueue<const SIMPLE: bool> {
    rows: Arc<Mutex<Vec<Value>>>,
    tabs_fail: Arc<AtomicBool>,
    tab_calls: Arc<AtomicUsize>,
    denied: Arc<AtomicBool>,
    /// 只为现有状态生成标签、不带「全部」，模拟按 viewer 可见站点生成的动态标签组。
    tabs_from_rows: bool,
}

impl<const SIMPLE: bool> ReviewQueue<SIMPLE> {
    fn seeded() -> Self {
        Self::with_rows(vec![
            json!({"id": 1, "title": "Order 1", "region": "us", "status": "pending"}),
            json!({"id": 2, "title": "Order 2", "region": "us", "status": "pending"}),
            json!({"id": 3, "title": "Order 3", "region": "eu", "status": "pending"}),
            json!({"id": 4, "title": "Order 4", "region": "us", "status": "approved"}),
        ])
    }

    fn with_rows(rows: Vec<Value>) -> Self {
        Self {
            rows: Arc::new(Mutex::new(rows)),
            tabs_fail: Arc::new(AtomicBool::new(false)),
            tab_calls: Arc::new(AtomicUsize::new(0)),
            denied: Arc::new(AtomicBool::new(false)),
            tabs_from_rows: false,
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

    fn has_filter_tabs() -> bool {
        true
    }

    fn header_stat_count() -> usize {
        2
    }

    async fn filter_tabs(&self, _viewer: &Viewer) -> Result<FilterTabs, ResourceError> {
        self.tab_calls.fetch_add(1, Ordering::SeqCst);
        if self.tabs_fail.load(Ordering::SeqCst) {
            return Err(ResourceError::failed("Tab source is down"));
        }
        if self.tabs_from_rows {
            return Ok(FilterTabs::make(
                ["pending", "approved", "rejected"]
                    .into_iter()
                    .filter(|status| self.count_status(status) > 0)
                    .map(|status| TableTab::make(status, status).filter("status", json!(status))),
            ));
        }
        let total = self.rows.lock().expect("rows lock").len() as u64;
        Ok(FilterTabs::make([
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
        ]))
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
        match self.denied.load(Ordering::SeqCst) {
            true => Err(ResourceError::denied("Reviews are off limits")),
            false => Ok(ResourceAccess::all()),
        }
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
        .html;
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
    let filtered_empty = crate::fly::strip_kx_anchors(
        &runtime
            .mount(
                "/reviews",
                Some("tab=approved&reviews_f_region=eu"),
                Viewer::anonymous(),
            )
            .await
            .expect("mount filtered empty")
            .html,
    );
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

#[tokio::test]
async fn a_viewer_denied_the_list_never_reaches_the_tab_source() {
    let queue = ReviewQueue::<false>::seeded();
    queue.denied.store(true, Ordering::SeqCst);
    let html = runtime_for(&queue)
        .mount("/reviews", Some("tab=pending"), Viewer::anonymous())
        .await
        .expect("mount denied list")
        .html;
    assert!(!html.contains("<table"), "{html}");
    assert_eq!(queue.tab_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_failing_tab_source_fails_the_mount_but_only_notifies_after_a_write() {
    let queue = ReviewQueue::<false>::seeded();
    let runtime = runtime_for(&queue);
    queue.tabs_fail.store(true, Ordering::SeqCst);
    let failed = runtime
        .mount("/reviews", None, Viewer::anonymous())
        .await
        .expect("mount with failing tabs")
        .html;
    assert!(!failed.contains("<table"), "{failed}");
    assert!(!failed.contains("Tab source is down"), "{failed}");
    assert!(failed.contains("The operation failed"), "{failed}");

    queue.tabs_fail.store(false, Ordering::SeqCst);
    let mut page = runtime
        .test("/reviews?tab=pending", Viewer::anonymous())
        .await
        .expect("mount review list");
    queue.tabs_fail.store(true, Ordering::SeqCst);
    let reply = page
        .call("$resource.action.approve", [json!("1")])
        .await
        .expect("approve with failing tabs");
    assert_eq!(reply.error, None);
    assert!(
        reply.effects.iter().any(|effect| matches!(
            effect,
            Effect::Morph { target, .. } if target == "livecell-notifications"
        )),
        "{:?}",
        reply.effects
    );
    page.assert_see("Order 2").assert_dont_see("Order 1");
}

#[tokio::test]
async fn a_tab_that_disappears_after_a_write_falls_back_to_the_default_tab_for_rows_and_highlight()
{
    let mut queue = ReviewQueue::<false>::with_rows(vec![
        json!({"id": 1, "title": "Order 1", "region": "eu", "status": "rejected"}),
        json!({"id": 2, "title": "Order 2", "region": "us", "status": "pending"}),
        json!({"id": 3, "title": "Order 3", "region": "us", "status": "approved"}),
    ]);
    queue.tabs_from_rows = true;
    let runtime = runtime_for(&queue);
    let mut page = runtime
        .test("/reviews?tab=pending", Viewer::anonymous())
        .await
        .expect("mount pending tab");
    page.assert_see("Order 2").assert_dont_see("Order 1");

    page.call("$resource.action.approve", [json!("2")])
        .await
        .expect("approve the only pending row");
    // 每页 2 条：不带默认标签的筛选时会列出 Order 1、2，带上 approved 筛选才是 Order 2、3。
    let html = crate::fly::strip_kx_anchors(page.html());
    assert!(!html.contains("data-tab=\"pending\""), "{html}");
    assert!(
        html.contains("data-tab=\"approved\" data-kxed-active=\"true\""),
        "{html}"
    );
    assert!(
        html.contains("Order 3") && !html.contains("Order 1"),
        "{html}"
    );
}

#[tokio::test]
async fn the_header_summary_sees_the_active_tab_filter() {
    let queue = ReviewQueue::<false>::seeded();
    let runtime = LivecellRuntime::default();
    runtime
        .page("/reviews", move || {
            ListPage::with_routes(queue.clone(), ResourceRoutes::new("/reviews")).header_summary(
                |_, _, query| {
                    let scope = query.filter("status").cloned().unwrap_or(Value::Null);
                    async move {
                        Ok(vec![crate::sdui::Stat::make(
                            "Scope",
                            format!("scope={scope}"),
                        )])
                    }
                },
            )
        })
        .expect("register review list route");
    for tab in ["pending", "approved", "rejected"] {
        let page = runtime
            .test(&format!("/reviews?tab={tab}"), Viewer::anonymous())
            .await
            .unwrap();
        page.assert_see(&format!("scope=\"{tab}\""));
    }
    let mut page = runtime
        .test("/reviews?tab=pending", Viewer::anonymous())
        .await
        .expect("mount pending tab");
    page.assert_see("scope=\"pending\"");

    page.call("$resource.action.approve", [json!("1")])
        .await
        .expect("approve a pending row");
    page.assert_see("scope=\"pending\"");
}

#[tokio::test]
async fn panel_defaults_filters_layout_applies_to_list_page_when_not_overridden() {
    use crate::fly::panel::{Panel, PanelAccess, PanelDefaults};
    use crate::sdui::table::FiltersLayout;

    struct AllowAll;

    impl PanelAccess for AllowAll {
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
            Ok(true)
        }
    }

    for (layout, filters, skeleton) in [
        (
            FiltersLayout::Bar,
            "class=\"kxed-bar-filter\"",
            "list/b1.4tc.2",
        ),
        (FiltersLayout::Query, "kxed-query-filter", "list/q1.4tc.2"),
    ] {
        let runtime = LivecellRuntime::default();
        Panel::new("admin", "/admin", Arc::new(AllowAll))
            .defaults(PanelDefaults::new().filters_layout(layout))
            .resource(ReviewQueue::<false>::seeded())
            .register(&runtime)
            .expect("register panel with a default filters layout");

        let page = runtime
            .test("/admin/review", Viewer::anonymous())
            .await
            .expect("mount list under panel defaults");
        let html = crate::fly::strip_kx_anchors(page.html());
        assert!(html.contains(filters), "{html}");
        assert!(
            html.contains(&format!("data-kxed-skeleton=\"{skeleton}\"")),
            "{html}"
        );
    }
}

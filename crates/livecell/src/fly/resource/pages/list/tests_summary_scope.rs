//! 列表页翻页、排序、改每页条数跳过 `header_summary` 与依赖查询的异步筛选选项重算；
//! 改筛选、搜索、切标签、写操作重载与自动刷新照常重算。

use super::ListPage;
use crate::fly::refresh::RefreshPolicy;
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::schema::Schema;
use crate::sdui::table::{
    FilterBar, FilterOption, FilterTabs, MemoryRecords, RecordPage, RecordSource, SelectFilter,
    Table, TableQuery, TableState, TableTab,
};
use crate::sdui::{LivecellRuntime, Stat, TextColumn, Viewer};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct SummaryScopeRes {
    rows: Arc<Mutex<Vec<Value>>>,
    filter_option_calls: Arc<AtomicUsize>,
}

impl SummaryScopeRes {
    fn new() -> Self {
        let rows = (1..=6)
            .map(|id| {
                json!({
                    "id": id,
                    "title": format!("Item {id}"),
                    "region": if id % 2 == 0 { "eu" } else { "us" },
                    "status": if id <= 4 { "active" } else { "archived" },
                })
            })
            .collect();
        Self {
            rows: Arc::new(Mutex::new(rows)),
            filter_option_calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl ResourceContract for SummaryScopeRes {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Order".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/orders")
    }

    fn has_filter_tabs() -> bool {
        true
    }

    async fn filter_tabs(&self, _viewer: &Viewer) -> Result<FilterTabs, ResourceError> {
        Ok(FilterTabs::make([
            TableTab::make("active", "Active").filter("status", json!("active")),
            TableTab::make("archived", "Archived").filter("status", json!("archived")),
        ]))
    }

    fn list_refresh(&self) -> Option<RefreshPolicy> {
        Some(RefreshPolicy::on_topic("orders.updated"))
    }

    fn table_for(&self, state: &TableState) -> Table {
        let calls = Arc::clone(&self.filter_option_calls);
        let region = SelectFilter::make("region")
            .label("区域")
            .options([FilterOption::new("us", "US"), FilterOption::new("eu", "EU")]);
        let dynamic = SelectFilter::make("channel")
            .label("渠道")
            .options_async_with_query(move |_viewer, _query| {
                let c = Arc::clone(&calls);
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(vec![FilterOption::new("direct", "Direct")])
                }
            });
        Table::make(state)
            .searchable()
            .column(TextColumn::make("title").label("Title").sortable())
            .filter_bar(FilterBar::new().basic(region).basic(dynamic))
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_per_page(2)
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = self.rows.lock().unwrap().clone();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.get("id").and_then(Value::as_i64) == Some(*id))
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing"))
    }

    async fn delete(&self, _: &Viewer, id: &i64) -> Result<(), ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .retain(|r| r.get("id").and_then(Value::as_i64) != Some(*id));
        Ok(())
    }
}

#[tokio::test]
async fn header_widgets_move_below_tabs_and_filters_only_when_asked() {
    for below in [false, true] {
        let runtime = LivecellRuntime::default();
        runtime
            .page("/orders", move || {
                let page = ListPage::make(SummaryScopeRes::new()).header_summary(|_, _, query| {
                    let region = query.filter("region").cloned().unwrap_or(Value::Null);
                    async move { Ok(vec![Stat::make("Scope", format!("in-{region}"))]) }
                });
                match below {
                    true => page.header_widgets_below_filters(),
                    false => page,
                }
            })
            .expect("register page");
        let mut page = runtime
            .test("/orders", Viewer::anonymous())
            .await
            .expect("mount");
        page.assert_see("in-null");
        for region in ["us", "eu"] {
            page.set("field:$table.orders.f_region", json!(region))
                .sync()
                .await
                .expect("filter");
            page.assert_see(&format!("in-\"{region}\""));
            let html = page.html();
            let at = |needle: &str| {
                assert_eq!(html.matches(needle).count(), 1, "{needle}: {html}");
                html.find(needle).expect(needle)
            };
            let widgets = at("data-kxed-header-widgets=\"true\"");
            let tabs = at("class=\"kxed-table-tabs\"");
            let filters = at("class=\"kxed-bar-filter\"");
            let rows = at("class=\"kxed-table-scroll\"");
            let expected = match below {
                true => [tabs, filters, widgets, rows],
                false => [widgets, tabs, filters, rows],
            };
            assert!(expected.is_sorted(), "{html}");
        }
    }
}

#[tokio::test]
async fn pagination_sort_and_per_page_skip_summary_while_scope_mutation_and_refresh_rerun() {
    let res = SummaryScopeRes::new();
    let summary_calls = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::default();

    let res_clone = res.clone();
    let calls_clone = Arc::clone(&summary_calls);
    runtime
        .page("/orders", move || {
            let counter = Arc::clone(&calls_clone);
            ListPage::make(res_clone.clone()).header_summary(move |_r, _viewer, _query| {
                let c = Arc::clone(&counter);
                async move {
                    let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                    Ok(vec![Stat::make("Calls", n.to_string())])
                }
            })
        })
        .expect("register page");

    let mut page = runtime
        .test("/orders", Viewer::anonymous())
        .await
        .expect("mount");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 1);
    assert_eq!(res.filter_option_calls.load(Ordering::SeqCst), 1);

    // 翻页、排序、改每页条数均不重跑表头汇总与依赖查询的筛选选项
    page.set("field:$table.orders.page", json!(2))
        .sync()
        .await
        .expect("page 2");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 1, "after page 2");
    page.set("field:$table.orders.sort", json!("title"))
        .sync()
        .await
        .expect("sort");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 1, "after sort");
    page.set("field:$table.orders.per_page", json!(10))
        .sync()
        .await
        .expect("per_page");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 1, "after per_page");
    assert_eq!(
        summary_calls.load(Ordering::SeqCst),
        1,
        "翻页、排序、改每页条数不应重跑 header_summary"
    );
    assert_eq!(
        res.filter_option_calls.load(Ordering::SeqCst),
        1,
        "翻页、排序、改每页条数不应重跑依赖查询的筛选选项"
    );

    // 改筛选 -> 重跑
    page.set("field:$table.orders.f_region", json!("eu"))
        .sync()
        .await
        .expect("filter");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 2);
    assert_eq!(res.filter_option_calls.load(Ordering::SeqCst), 2);

    // 改搜索 -> 重跑
    page.set("field:$table.orders.search", json!("Item"))
        .sync()
        .await
        .expect("search");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 3);
    assert_eq!(res.filter_option_calls.load(Ordering::SeqCst), 3);

    // 切标签 -> 重跑
    page.set("field:$table.orders.tab", json!("archived"))
        .sync()
        .await
        .expect("switch tab");
    assert_eq!(summary_calls.load(Ordering::SeqCst), 4);
    assert_eq!(res.filter_option_calls.load(Ordering::SeqCst), 4);

    // 切回 active，验证删除记录（写操作）重跑 header_summary
    page.set("field:$table.orders.tab", json!("active"))
        .sync()
        .await
        .expect("switch back");
    let before_delete = summary_calls.load(Ordering::SeqCst);

    page.call("$resource.delete", [json!("2")])
        .await
        .expect("delete record");
    assert_eq!(
        summary_calls.load(Ordering::SeqCst),
        before_delete + 1,
        "删除记录后必须重算 header_summary"
    );

    // 自动刷新（silent_reload）必须重算 header_summary
    let auto_calls = Arc::new(AtomicUsize::new(0));
    let auto_counter = Arc::clone(&auto_calls);
    let mut direct_page = ListPage::make(res.clone()).header_summary(move |_r, _v, _q| {
        let c = Arc::clone(&auto_counter);
        async move {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(vec![Stat::make("Calls", "1")])
        }
    });
    let viewer = Viewer::anonymous();
    let mut mctx = crate::sdui::MountCtx::new(
        "/orders",
        Arc::from("/orders"),
        Default::default(),
        None,
        &viewer,
        crate::live::MountReason::Initial,
    );
    crate::sdui::LiveComponent::mount(&mut direct_page, &mut mctx)
        .await
        .expect("direct mount");
    assert_eq!(auto_calls.load(Ordering::SeqCst), 1);

    let mut ectx = crate::sdui::EventCtx::new(&viewer);
    direct_page
        .silent_reload(&mut ectx)
        .await
        .expect("silent_reload");
    assert_eq!(
        auto_calls.load(Ordering::SeqCst),
        2,
        "自动刷新必须重算 header_summary"
    );
}

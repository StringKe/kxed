//! ListPage `options_async` 在查询表单与次级高级规则弹窗间的缓存共享测试。

use super::ListPage;
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::schema::Schema;
use crate::sdui::table::{
    FilterBar, FilterBuilder, FilterCondition, FilterField, FilterOption, MemoryRecords,
    RecordPage, RecordSource, SelectFilter, Table, TableQuery, TableState,
};
use crate::sdui::{LivecellRuntime, TextColumn, Viewer};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn options_async_shares_cached_options_between_query_filter_and_advanced_modal() {
    #[derive(Clone)]
    struct AsyncRes(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl ResourceContract for AsyncRes {
        type Record = Value;
        type Id = u64;
        fn label() -> String {
            "Item".to_owned()
        }
        fn table_for(&self, state: &TableState) -> Table {
            let (rl, tl) = (self.0.clone(), self.1.clone());
            let builder = FilterBuilder::new()
                .field(FilterField::select("region").label("区域"))
                .field(
                    FilterField::select("tag")
                        .label("标签")
                        .options_async(move |_| {
                            let c = tl.clone();
                            async move {
                                c.fetch_add(1, Ordering::SeqCst);
                                Ok(vec![FilterOption::new("vip", "VIP 客户")])
                            }
                        }),
                );
            let region = SelectFilter::make("region")
                .label("区域")
                .options_async(move |_| {
                    let c = rl.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        Ok(vec![FilterOption::new("dubai", "迪拜节点")])
                    }
                });
            Table::make(state)
                .column(TextColumn::make("title").label("Title"))
                .filter_bar(
                    FilterBar::new()
                        .query()
                        .basic(region)
                        .advanced_modal(builder),
                )
        }
        fn form() -> Schema {
            Schema::new()
        }
        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }
        async fn list(&self, _: &Viewer, q: &TableQuery) -> Result<RecordPage, ResourceError> {
            Ok(
                MemoryRecords::new(vec![json!({"id": 1, "title": "R1", "region": "dubai"})])
                    .load(q)
                    .await?,
            )
        }
        async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
            Err(ResourceError::not_found("not found"))
        }
    }
    let res = AsyncRes(Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let runtime = LivecellRuntime::default();
    let cloned = res.clone();
    runtime
        .page("/items", move || {
            ListPage::with_routes(cloned.clone(), ResourceRoutes::new("/items"))
        })
        .expect("reg");
    let conds = serde_json::to_string(&vec![
        FilterCondition::eq("region", "dubai"),
        FilterCondition::in_values("tag", ["vip"]),
    ])
    .unwrap();
    let page = runtime
        .test(&format!("/items?items_fc={conds}"), Viewer::anonymous())
        .await
        .expect("mount");
    let html = crate::fly::strip_kx_anchors(page.html());
    assert_eq!(res.0.load(Ordering::SeqCst), 1);
    assert_eq!(res.1.load(Ordering::SeqCst), 1);
    assert!(
        html.contains("迪拜节点") && html.contains("VIP 客户"),
        "{html}"
    );
}

#[tokio::test]
async fn select_filter_options_async_with_query_cascades_on_reload() {
    #[derive(Clone)]
    struct CascadingRes;
    impl ResourceContract for CascadingRes {
        type Record = Value;
        type Id = u64;
        fn label() -> String {
            "Report".to_owned()
        }
        fn table_for(&self, state: &TableState) -> Table {
            let site = SelectFilter::make("site").label("站点").options([
                FilterOption::new("s1", "站点一"),
                FilterOption::new("s2", "站点二"),
            ]);
            let channel = SelectFilter::make("channel")
                .label("渠道")
                .options_async_with_query(|_viewer, query| {
                    let site = query
                        .filter("site")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    async move {
                        Ok(match site.as_str() {
                            "s2" => vec![FilterOption::new("c2", "站点二专属渠道")],
                            _ => vec![FilterOption::new("c1", "站点一专属渠道")],
                        })
                    }
                });
            Table::make(state)
                .column(TextColumn::make("title").label("Title"))
                .filter_bar(FilterBar::new().basic(site).basic(channel))
        }
        fn form() -> Schema {
            Schema::new()
        }
        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }
        async fn list(&self, _: &Viewer, q: &TableQuery) -> Result<RecordPage, ResourceError> {
            Ok(MemoryRecords::new(vec![json!({"id": 1, "title": "Row"})])
                .load(q)
                .await?)
        }
    }

    let runtime = LivecellRuntime::default();
    runtime
        .page("/reports", || {
            ListPage::with_routes(CascadingRes, ResourceRoutes::new("/reports"))
        })
        .expect("reg");
    let mut page = runtime
        .test("/reports?reports_f_site=s1", Viewer::anonymous())
        .await
        .expect("mount");
    let html1 = crate::fly::strip_kx_anchors(page.html());
    assert!(html1.contains("站点一专属渠道"), "{html1}");
    assert!(!html1.contains("站点二专属渠道"), "{html1}");

    page.set("field:$table.reports.f_site", json!("s2"))
        .sync()
        .await
        .expect("switch site filter");
    let html2 = crate::fly::strip_kx_anchors(page.html());
    assert!(html2.contains("站点二专属渠道"), "{html2}");
    assert!(!html2.contains("站点一专属渠道"), "{html2}");
}
